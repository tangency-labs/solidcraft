//! Persistent names follow the kernel's exact face history: a reference to a face or edge finds
//! the face it was made on after upstream edits that split, merge, mirror, shrink or move what it
//! names, or says it could not. It never quietly attaches to another face, which is what finding
//! names again by sampling geometry could do.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;

use crate::Session;

/// Refs #7843: both flat walls of a cornered sweep accept attached sketches.
#[test]
fn cornered_sweep_walls_accept_attached_sketches() {
    for face in [[10, 5, 0], [35, 10, 0]] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 30]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "prof"}));
        run(&mut s, "sketch.line", json!({"points": [[-5, -5], [5, -5], [5, 5], [-5, 5]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.sweep", json!({"sketch": "prof", "path_sketch": "path", "path": ["l1", "l2"], "operation": "new"}));
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": face}, "name": "wall"}));
        assert_eq!(made["attachment"], "exact_face", "wall at {face:?}: {made}");
        assert_eq!(made["created"]["curves"].as_array().unwrap().len(), 4, "wall at {face:?}: {made}");
        run(&mut s, "sketch.finish", json!({}));
        // A 10×10 section follows two 30 mm legs. At the mitre, the
        // outer half's extra material balances the inner half's missing material.
        let state = s.world_state().unwrap();
        let body = &state.body("Body1").unwrap().body;
        let measured = solidcraft_kernel::measure(body).unwrap();
        assert!((measured.volume - 100.0 * (30.0 + 30.0)).abs() < 1e-6, "wall at {face:?}: expected 6000 mm³, measured {} mm³", measured.volume);
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn id(s: &Session, name: &str) -> u64 {
    s.doc.features.iter().rev().find(|f| f.name == name).map(|f| f.id).unwrap_or_else(|| panic!("feature {name}"))
}

fn warning(s: &Session, name: &str) -> Option<String> {
    s.model.result(id(s, name)).and_then(|r| r.warning.clone())
}

fn error(s: &Session, name: &str) -> Option<String> {
    s.model.result(id(s, name)).and_then(|r| r.error.clone())
}

/// The reference feature `name` failed on, asking for it to be picked again.
fn reselect(s: &Session, name: &str) -> Option<String> {
    let error = error(s, name)?;
    solidcraft_doc::reselect_parts(&error).filter(|(feature, _)| *feature == name).map(|(_, reference)| reference.to_string())
}

/// Whether any body holds `p`.
fn solid_at(s: &Session, p: [f64; 3]) -> bool {
    s.model.state().bodies.iter().any(|b| b.body.classify_point(Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
}

/// What a Fillet or Chamfer says of an edge it takes where it was picked, when its saved name finds
/// another one, and when it finds none.
const NAME_FINDS_ANOTHER_EDGE: &str = "now finds another edge. At the next size change it can move there.";
const NAME_FINDS_NO_EDGE: &str = "its saved name finds no edge now. At the next size change the ";

/// Which body holds `p`.
fn body_at(s: &Session, p: [f64; 3]) -> Option<String> {
    s.model
        .state()
        .bodies
        .iter()
        .find(|b| b.body.classify_point(Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
        .map(|b| b.name.clone())
}

fn names(s: &Session, body: &str) -> Vec<(String, bool)> {
    let state = s.model.state();
    let b = state.body(body).unwrap_or_else(|| panic!("body {body}"));
    let names = solidcraft_doc::naming::face_names(b);
    names.iter().enumerate().map(|(i, n)| (n.clone(), solidcraft_doc::naming::face_name_exact(b, i))).collect()
}

/// A 40 x 30 x 10 block ("Block": sketch lines l1 bottom, l2 right, l3 top, l4 left).
fn block(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
}

/// A slot across the block from x = `slot_x` to `slot_x + slot_w`, from z = `floor` up through
/// the top: it splits the top (and, cut to the floor, the block) in two.
fn slot(s: &mut Session, floor: f64) {
    run(s, "parameters.add", json!({"name": "slot_x", "expression": "15 mm"}));
    run(s, "parameters.add", json!({"name": "slot_w", "expression": "10 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "SlotSketch"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [15, -5], "p1": [25, 35]}));
    run(s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "slot_x"}));
    run(s, "sketch.dimension", json!({"entities": ["l1"], "value": "slot_w"}));
    run(s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "SlotSketch", "distance": 12, "operation": "cut", "name": "Slot"});
    if floor > 0.0 {
        p["start_offset"] = json!(floor);
    }
    run(s, "solid.extrude", p);
}

fn change(s: &mut Session, name: &str, expression: &str) {
    run(s, "parameters.change", json!({"name": name, "expression": expression}));
}

#[test]
fn faces_built_from_a_profile_are_named_exactly() {
    let mut s = crate::session();
    block(&mut s);
    slot(&mut s, 5.0);
    let block = id(&s, "Block");
    let cut = id(&s, "Slot");
    let n = names(&s, "Body1");
    assert!(n.iter().all(|(_, exact)| *exact), "{n:?}");
    let has = |want: &str| n.iter().any(|(x, _)| x == want);
    // The top is in two pieces, each told apart by the walls only it touches.
    assert!(has(&format!("F{block}:top#[F{block}:side:l4,F{cut}:side:l4]")), "{n:?}");
    assert!(has(&format!("F{block}:top#[F{block}:side:l2,F{cut}:side:l2]")), "{n:?}");
    // The slot's floor is its start cap (above the sketch plane), its walls its sketch curves.
    for want in [format!("F{cut}:top"), format!("F{cut}:side:l2"), format!("F{cut}:side:l4"), format!("F{block}:start")] {
        assert!(has(&want), "{want} in {n:?}");
    }
}

#[test]
fn an_upstream_cut_that_splits_a_face_keeps_the_edge_that_bounded_it() {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2, "name": "Round"}));
    let block = id(&s, "Block");
    let round = s.doc.find_feature("Round").cloned().unwrap();
    assert_eq!(round.edge_names, vec![format!("F{block}:side:l2|F{block}:top")]);
    // Upstream of the fillet, a slot splits the top it bounds.
    run(&mut s, "timeline.roll_to", json!({"feature": "Block"}));
    slot(&mut s, 5.0);
    run(&mut s, "timeline.roll_to", json!({}));
    assert_eq!(error(&s, "Round"), None);
    // Only one edge runs between the right wall and a piece of the top: the same edge.
    assert_eq!(warning(&s, "Round"), None);
    let strip = (4.0 - std::f64::consts::PI) * 30.0;
    let v = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - (12000.0 - 10.0 * 30.0 * 5.0 - strip)).abs() < 0.05, "{v}");
    assert!(!solid_at(&s, [39.9, 15.0, 9.9]), "the right top edge is rounded");
    assert!(solid_at(&s, [0.1, 15.0, 9.9]), "the left one is not");
}

/// Three pockets of a pattern open onto the block's front wall, and a channel at their depth
/// joins their floors into one face: the three edges between the wall and that floor share one
/// name, numbered by where they lie, and a chamfer keeps all three. With the channel shallower,
/// each pocket has its own floor again, and only the first pocket's edge lies between the wall
/// and the floor the names name. The chamfer asks for its edges again instead of chamfering
/// that one edge for all three (#13332); with the floors joined again, it finds all three.
#[test]
fn edges_numbered_between_two_faces_are_not_all_taken_for_the_one_left_there() {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "channel_floor", "expression": "5 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3, -5], "p1": [9, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "PocketSketch", "distance": 12, "start_offset": 5, "operation": "cut", "name": "Pocket"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 12, "name": "Row"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ChannelSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3, 3], "p1": [33, 9]}));
    run(&mut s, "sketch.finish", json!({}));
    let channel = json!({"sketch": "ChannelSketch", "distance": 12, "start_offset": "channel_floor", "operation": "cut", "name": "Channel"});
    run(&mut s, "solid.extrude", channel);
    run(&mut s, "solid.chamfer", json!({"edges": [[6, 0, 5], [18, 0, 5], [30, 0, 5]], "distance": 1, "name": "Chamfer"}));
    let (block, pocket) = (id(&s, "Block"), id(&s, "Pocket"));
    let chamfer = s.doc.find_feature("Chamfer").cloned().unwrap();
    let mut stored = chamfer.edge_names.clone();
    stored.sort();
    assert_eq!(stored, (1..=3).map(|k| format!("F{block}:side:l1|F{pocket}:top~{k}")).collect::<Vec<_>>());
    // Inside the block just below each pocket's floor, at the front: cut away by a chamfer there.
    let chamfered = |s: &Session| [6.0, 18.0, 30.0].map(|x| !solid_at(s, [x, 0.2, 4.8]));
    assert_eq!(chamfered(&s), [true; 3]);

    change(&mut s, "channel_floor", "6 mm");
    let asked = reselect(&s, "Chamfer");
    assert!(asked.as_ref().is_some_and(|name| chamfer.edge_names.contains(name)), "{asked:?}, {:?}", error(&s, "Chamfer"));
    assert_eq!(chamfered(&s), [false; 3], "no pocket's edge is chamfered for another's");

    change(&mut s, "channel_floor", "5 mm");
    assert_eq!(error(&s, "Chamfer"), None);
    assert_eq!(chamfered(&s), [true; 3]);
}

/// The design of [`edges_numbered_between_two_faces_are_not_all_taken_for_the_one_left_there`]
/// (its channel joining the pockets' floors) with its chamfer on one edge only, stored as
/// `edge_name` and picked at `pick`, opened again.
fn pocket_chamfer_reopened(edge_name: &str, pick: [f64; 3]) -> Session {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3, -5], "p1": [9, 6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "PocketSketch", "distance": 12, "start_offset": 5, "operation": "cut", "name": "Pocket"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 12, "name": "Row"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ChannelSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3, 3], "p1": [33, 9]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "ChannelSketch", "distance": 12, "start_offset": 5, "operation": "cut", "name": "Channel"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[18, 0, 5]], "distance": 1, "name": "Chamfer"}));
    let (block, pocket) = (id(&s, "Block"), id(&s, "Pocket"));
    let edge_name = edge_name.replace("{block}", &block.to_string()).replace("{pocket}", &pocket.to_string());
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let chamfer = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Chamfer").expect("the chamfer");
    chamfer["edge_names"] = json!([edge_name]);
    chamfer["edges"] = json!([pick]);
    crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap())
}

/// A design saved before #22623 can number pieces of an edge past the last one a build makes
/// now: where a boolean left a counterbore's rim in fifteen pieces, each named for the top and
/// the counterbore's wall and told apart only by a number along where they lie, the boolean now
/// merges what it cut apart and leaves fewer, and a chamfer saved on piece 14 found no edge.
/// Three pocket edges between the block's front wall and the floor a channel joins stand in for
/// the rim's pieces here: a chamfer saved on edge `~7` of them, picked partway along the middle
/// pocket's edge, chamfers that edge, the one its pick lies on, and no other. A pick on none of
/// them, or on an edge between other faces, says nothing, and the chamfer asks for its edge again.
#[test]
fn a_numbered_edge_past_the_last_piece_is_the_piece_its_pick_lies_on() {
    let chamfered = |s: &Session| [6.0, 17.0, 30.0].map(|x| !solid_at(s, [x, 0.2, 4.8]));
    let saved = "F{block}:side:l1|F{pocket}:top~7";

    let s = pocket_chamfer_reopened(saved, [17.0, 0.0, 5.0]);
    assert_eq!(error(&s, "Chamfer"), None);
    assert_eq!(chamfered(&s), [false, true, false]);

    // Between the pockets, on the front wall's top edge (another pair of faces), and in the
    // middle of the front wall (on no edge): nothing tells which piece was meant.
    for pick in [[12.0, 0.0, 10.0], [12.0, 0.0, 7.0]] {
        let s = pocket_chamfer_reopened(saved, pick);
        assert!(reselect(&s, "Chamfer").is_some_and(|name| name.ends_with("~7")), "{pick:?}: {:?}", error(&s, "Chamfer"));
        assert_eq!(chamfered(&s), [false; 3], "{pick:?}");
    }
}

#[test]
fn a_blend_follows_its_named_edge_to_a_moved_lid_instead_of_the_body_below() {
    for (command, size, removed) in [("solid.fillet", "radius", (4.0 - std::f64::consts::PI) * 5.0), ("solid.chamfer", "distance", 2.0 * 5.0)] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "height", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "height", "corner": [0, 0, 0]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "LidSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "start_offset": "height", "name": "Lid"}));
        run(&mut s, command, json!({"edges": [[40, 30, 12.5]], size: 2, "name": "Blend"}));
        let blend = s.doc.find_feature("Blend").unwrap();
        assert!(blend.edge_names.iter().all(|n| !n.is_empty()));
        // Exercise the saved reference, including files with no explicit target body.
        let mut s = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        s.refresh();

        // The old pick lies on the lower body's edge after this edit. The saved name
        // still identifies the lid's edge, now at z = 20..25.
        change(&mut s, "height", "20 mm");
        assert_eq!(error(&s, "Blend"), None, "{command}");
        assert_eq!(warning(&s, "Blend"), None, "{command}");
        let state = s.model.state();
        let base = state.body("Body1").unwrap();
        let lid = state.body("Body2").unwrap();
        let base_volume = solidcraft_kernel::measure(&base.body).unwrap().volume;
        let lid_volume = solidcraft_kernel::measure(&lid.body).unwrap().volume;
        assert!((base_volume - 24000.0).abs() < 0.01, "{command}: the base stays sharp: {base_volume}");
        assert!((lid_volume - (6000.0 - removed)).abs() < 0.01, "{command}: the lid keeps its blend: {lid_volume}");
        assert_eq!(base.body.classify_point(Vec3::new(39.9, 29.9, 12.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(lid.body.classify_point(Vec3::new(39.9, 29.9, 22.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    }
}

#[test]
fn a_piece_keeps_its_identity_when_the_cut_that_made_it_moves_or_shrinks() {
    let mut s = crate::session();
    block(&mut s);
    slot(&mut s, 5.0);
    let block = id(&s, "Block");
    let cut = id(&s, "Slot");
    // Raise the piece right of the slot, picked near the slot.
    run(&mut s, "solid.offset_face", json!({"faces": [[27, 15, 10]], "distance": 2, "name": "Raise"}));
    let raise = s.doc.find_feature("Raise").cloned().unwrap();
    assert_eq!(raise.face_names, vec![format!("F{block}:top#[F{block}:side:l2,F{cut}:side:l2]")]);
    assert!(solid_at(&s, [27.0, 15.0, 11.0]) && solid_at(&s, [39.0, 15.0, 11.0]) && !solid_at(&s, [10.0, 15.0, 11.0]));
    // The slot moves right past the picked point, which now lies on the other piece: the name,
    // not the point, says which piece was raised.
    change(&mut s, "slot_x", "28 mm");
    assert_eq!(error(&s, "Raise"), None);
    assert_eq!(warning(&s, "Raise"), None);
    assert!(solid_at(&s, [39.0, 15.0, 11.0]), "the right piece is still the raised one");
    assert!(!solid_at(&s, [27.0, 15.0, 11.0]) && !solid_at(&s, [10.0, 15.0, 11.0]), "the left piece is not raised");
    // Shrunk to a sliver, the slot still splits the top: the same piece, exactly.
    change(&mut s, "slot_w", "0.05 mm");
    assert_eq!(warning(&s, "Raise"), None);
    assert!(solid_at(&s, [39.0, 15.0, 11.0]) && !solid_at(&s, [27.0, 15.0, 11.0]));
    // Gone altogether (suppressed), the top is whole again, which is not the piece: the raise
    // fails, asking for its face again, never guessed.
    run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
    assert_eq!(reselect(&s, "Raise").as_ref(), raise.face_names.first());
}

/// A face merged into another is not the face that was picked: the feature on it fails, asking
/// for its face again; when the faces part again, the reference finds its face.
#[test]
fn a_face_merged_into_another_asks_for_its_face_again() {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "boss_h", "expression": "5 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [60, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": "boss_h", "operation": "join", "name": "Boss"}));
    let boss = id(&s, "Boss");
    run(&mut s, "solid.offset_face", json!({"faces": [[50, 15, 5]], "distance": 1, "name": "Raise"}));
    let raise = s.doc.find_feature("Raise").cloned().unwrap();
    assert_eq!(raise.face_names, vec![format!("F{boss}:top")]);
    assert!(solid_at(&s, [50.0, 15.0, 5.5]) && !solid_at(&s, [50.0, 15.0, 6.5]));
    // As tall as the block, the boss's top and the block's are one face: not the boss's top.
    change(&mut s, "boss_h", "10 mm");
    assert_eq!(reselect(&s, "Raise").as_ref(), raise.face_names.first());
    assert!(!solid_at(&s, [50.0, 15.0, 10.5]) && !solid_at(&s, [20.0, 15.0, 10.5]), "nothing is raised");
    change(&mut s, "boss_h", "5 mm");
    assert_eq!(error(&s, "Raise"), None);
    assert!(solid_at(&s, [50.0, 15.0, 5.5]) && !solid_at(&s, [20.0, 15.0, 10.5]));
}

fn chamfered_mirror_pair() -> Session {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "hole_x", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 15], "radius": 3, "id": "c"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "c.center"], "type": "horizontal", "value": "hole_x"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "c.center"], "type": "vertical", "value": "15 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": 10, "operation": "cut", "name": "Hole"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "name": "Twin"}));
    let twin = id(&s, "Twin");
    // Chamfer the twin's rim (at x = 30) only.
    run(&mut s, "solid.chamfer", json!({"edges": [[33, 15, 10]], "distance": 1, "name": "Bevel"}));
    let bevel = s.doc.find_feature("Bevel").unwrap();
    assert!(!bevel.edge_names.is_empty());
    assert!(bevel.edge_names.iter().all(|n| n.contains(&format!("@F{twin}.1"))), "{:?}", bevel.edge_names);
    s
}

#[test]
fn mirrored_twins_keep_their_own_edges() {
    let mut s = chamfered_mirror_pair();
    let rim = |c: f64| [c + 3.5, 15.0, 9.8];
    assert!(!solid_at(&s, rim(30.0)) && solid_at(&s, rim(10.0)));
    // The holes move toward each other: the chamfer's picked point is now off both rims, and
    // the twin is the hole nearer it than its source is. Its name says which.
    change(&mut s, "hole_x", "14 mm");
    assert_eq!(error(&s, "Bevel"), None);
    assert_eq!(warning(&s, "Bevel"), None);
    assert!(!solid_at(&s, rim(26.0)), "the twin's rim is chamfered");
    assert!(solid_at(&s, rim(14.0)), "its source's is not");
}

/// #23: the old pick is exactly on the other rim after the swap. Even the volume is unchanged.
#[test]
fn a_chamfer_follows_the_mirrored_hole_when_the_holes_exchange_places() {
    let mut s = chamfered_mirror_pair();
    let saved = s.doc.find_feature("Bevel").unwrap().edge_names.clone();
    let check = |s: &Session, mirror_x: f64, source_x: f64| {
        assert_eq!(error(s, "Bevel"), None);
        assert_eq!(warning(s, "Bevel"), None);
        assert_eq!(s.doc.find_feature("Bevel").unwrap().edge_names, saved);
        // At z = 9.8 the 1 mm chamfer opens the radius 3 bore to 3.8 mm.
        assert!(!solid_at(s, [mirror_x + 3.5, 15.0, 9.8]), "mirror at {mirror_x} should have the chamfer");
        assert!(solid_at(s, [source_x + 3.5, 15.0, 9.8]), "source at {source_x} should keep its sharp rim");
    };
    check(&s, 30.0, 10.0);
    change(&mut s, "hole_x", "30 mm");
    check(&s, 10.0, 30.0);
    run(&mut s, "edit.undo", json!({}));
    check(&s, 30.0, 10.0);
    run(&mut s, "edit.redo", json!({}));
    check(&s, 10.0, 30.0);

    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    cold.model.no_cache = true;
    cold.refresh();
    check(&cold, 10.0, 30.0);
}

#[test]
fn pieces_of_a_cut_body_keep_their_body_names_when_the_cut_moves() {
    let mut s = crate::session();
    block(&mut s);
    slot(&mut s, 0.0);
    let right = body_at(&s, [39.0, 15.0, 5.0]).unwrap();
    let left = body_at(&s, [1.0, 15.0, 5.0]).unwrap();
    assert_ne!(right, left);
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2, "name": "Round"}));
    for x in ["5 mm", "22 mm", "15 mm", "2 mm"] {
        change(&mut s, "slot_x", x);
        assert_eq!(body_at(&s, [39.0, 15.0, 5.0]), Some(right.clone()), "slot at {x}");
        assert_eq!(body_at(&s, [1.0, 15.0, 5.0]), Some(left.clone()), "slot at {x}");
        assert_eq!(error(&s, "Round"), None, "slot at {x}");
        assert_eq!(warning(&s, "Round"), None, "slot at {x}");
        assert!(!solid_at(&s, [39.9, 15.0, 9.9]), "slot at {x}");
        // Faces of the pieces, of one face cut in two, are told apart across the bodies.
        let all: Vec<String> = [&right, &left].iter().flat_map(|b| names(&s, b)).map(|(n, _)| n).collect();
        let unique: std::collections::BTreeSet<&String> = all.iter().collect();
        assert_eq!(unique.len(), all.len(), "{all:?}");
    }
}

/// A hole that cuts a body in three pieces names them as the design names them when it is
/// evaluated again from the names it pinned, as on opening it. Found by the model fuzzer: the two
/// smaller pieces swapped names there, so a later feature naming one of them met the other.
#[test]
fn pieces_of_a_cut_keep_their_names_when_the_design_is_evaluated_again() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "name": "P8", "offset": 5}));
    run(&mut s, "sketch.create", json!({"plane": "P8"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-7, -9], "p1": [5, -7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.circle.center", json!({"center": [7, -3], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join"}));
    run(&mut s, "solid.hole", json!({"depth": 14, "diameter": 5, "position": [-1, 10, 8]}));
    // Each body by name, with where it is (two pieces have the same volume).
    let pieces = |st: &solidcraft_doc::ModelState| -> Vec<(String, String)> {
        st.bodies
            .iter()
            .map(|b| {
                let m = solidcraft_kernel::measure(&b.body).unwrap();
                (b.name.clone(), format!("{:.3} {:.3} {:.3} {:.3}", m.volume, m.centroid.x, m.centroid.y, m.centroid.z))
            })
            .collect()
    };
    let live = pieces(&s.model.state());
    assert_eq!(live.len(), 3, "{live:?}");
    let mut again = solidcraft_doc::Model::new();
    again.no_cache = true;
    again.evaluate(&s.doc);
    assert_eq!(pieces(&again.state()), live);
}

#[test]
fn an_aligned_body_keeps_exact_names_when_its_dimensions_change() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "len"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    // A rigid alignment preserves face ownership, even where the new position does not
    // overlap the old face. The top ends at z = 12.
    run(&mut s, "solid.align", json!({"bodies": ["Body1"], "from": [0, 0, 0], "to": [0, 0, 2], "name": "Lift"}));
    let state = s.model.state();
    let body = state.bodies.first().unwrap();
    assert!((0..solidcraft_doc::naming::face_names(body).len()).all(|i| solidcraft_doc::naming::face_name_exact(body, i)));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 12]], "radius": 2, "name": "Round"}));
    // Where it was picked, the pick and the name agree: nothing to say.
    assert_eq!(warning(&s, "Round"), None);
    // The saved pick is now elsewhere; exact history still identifies the same edge.
    change(&mut s, "len", "50 mm");
    assert_eq!(error(&s, "Round"), None);
    assert_eq!(warning(&s, "Round"), None);
    assert!(!solid_at(&s, [49.9, 15.0, 11.9]));
}

/// The #20288 topology: twelve chamfered box edges, including all eight three-way corners.
fn box_chamfered_on_every_edge() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Box"}));
    run(
        &mut s,
        "solid.chamfer",
        json!({"body": "Box", "distance": 1, "name": "Bevel", "tangent_chain": false, "edges": [
            [20, 0, 0], [20, 30, 0], [20, 0, 10], [20, 30, 10],
            [0, 15, 0], [40, 15, 0], [0, 15, 10], [40, 15, 10],
            [0, 0, 5], [40, 0, 5], [0, 30, 5], [40, 30, 5]
        ]}),
    );
    s
}

#[test]
fn align_keeps_every_face_pair_of_a_box_chamfered_on_twelve_edges() {
    // Fixed interior picks: the midpoint of each of the chamfered box's 48 edges.
    // Columns are the original, translated, and quarter-turned positions, written as
    // literals from the chamfered box's edge list, independently of Align.
    let samples = [
        ([0., 1., 5.], [100., 81., 55.], [0., 85., -1.]),
        ([0., 15., 9.], [100., 95., 59.], [0., 89., -15.]),
        ([0., 15., 1.], [100., 95., 51.], [0., 81., -15.]),
        ([0., 29., 5.], [100., 109., 55.], [0., 85., -29.]),
        ([0.25, 0.75, 0.75], [100.25, 80.75, 50.75], [0.25, 80.75, -0.75]),
        ([0.25, 0.75, 9.25], [100.25, 80.75, 59.25], [0.25, 89.25, -0.75]),
        ([0.25, 29.25, 0.75], [100.25, 109.25, 50.75], [0.25, 80.75, -29.25]),
        ([0.25, 29.25, 9.25], [100.25, 109.25, 59.25], [0.25, 89.25, -29.25]),
        ([0.75, 0.25, 0.75], [100.75, 80.25, 50.75], [0.75, 80.75, -0.25]),
        ([0.75, 0.25, 9.25], [100.75, 80.25, 59.25], [0.75, 89.25, -0.25]),
        ([0.75, 0.75, 0.25], [100.75, 80.75, 50.25], [0.75, 80.25, -0.75]),
        ([0.75, 0.75, 9.75], [100.75, 80.75, 59.75], [0.75, 89.75, -0.75]),
        ([0.75, 29.25, 0.25], [100.75, 109.25, 50.25], [0.75, 80.25, -29.25]),
        ([0.75, 29.25, 9.75], [100.75, 109.25, 59.75], [0.75, 89.75, -29.25]),
        ([0.75, 29.75, 0.75], [100.75, 109.75, 50.75], [0.75, 80.75, -29.75]),
        ([0.75, 29.75, 9.25], [100.75, 109.75, 59.25], [0.75, 89.25, -29.75]),
        ([1., 0., 5.], [101., 80., 55.], [1., 85., 0.]),
        ([1., 15., 10.], [101., 95., 60.], [1., 90., -15.]),
        ([1., 15., 0.], [101., 95., 50.], [1., 80., -15.]),
        ([1., 30., 5.], [101., 110., 55.], [1., 85., -30.]),
        ([20., 0., 1.], [120., 80., 51.], [20., 81., 0.]),
        ([20., 0., 9.], [120., 80., 59.], [20., 89., 0.]),
        ([20., 1., 0.], [120., 81., 50.], [20., 80., -1.]),
        ([20., 1., 10.], [120., 81., 60.], [20., 90., -1.]),
        ([20., 29., 0.], [120., 109., 50.], [20., 80., -29.]),
        ([20., 29., 10.], [120., 109., 60.], [20., 90., -29.]),
        ([20., 30., 1.], [120., 110., 51.], [20., 81., -30.]),
        ([20., 30., 9.], [120., 110., 59.], [20., 89., -30.]),
        ([39., 0., 5.], [139., 80., 55.], [39., 85., 0.]),
        ([39., 15., 10.], [139., 95., 60.], [39., 90., -15.]),
        ([39., 15., 0.], [139., 95., 50.], [39., 80., -15.]),
        ([39., 30., 5.], [139., 110., 55.], [39., 85., -30.]),
        ([39.25, 0.25, 0.75], [139.25, 80.25, 50.75], [39.25, 80.75, -0.25]),
        ([39.25, 0.25, 9.25], [139.25, 80.25, 59.25], [39.25, 89.25, -0.25]),
        ([39.25, 0.75, 0.25], [139.25, 80.75, 50.25], [39.25, 80.25, -0.75]),
        ([39.25, 0.75, 9.75], [139.25, 80.75, 59.75], [39.25, 89.75, -0.75]),
        ([39.25, 29.25, 0.25], [139.25, 109.25, 50.25], [39.25, 80.25, -29.25]),
        ([39.25, 29.25, 9.75], [139.25, 109.25, 59.75], [39.25, 89.75, -29.25]),
        ([39.25, 29.75, 0.75], [139.25, 109.75, 50.75], [39.25, 80.75, -29.75]),
        ([39.25, 29.75, 9.25], [139.25, 109.75, 59.25], [39.25, 89.25, -29.75]),
        ([39.75, 0.75, 0.75], [139.75, 80.75, 50.75], [39.75, 80.75, -0.75]),
        ([39.75, 0.75, 9.25], [139.75, 80.75, 59.25], [39.75, 89.25, -0.75]),
        ([39.75, 29.25, 0.75], [139.75, 109.25, 50.75], [39.75, 80.75, -29.25]),
        ([39.75, 29.25, 9.25], [139.75, 109.25, 59.25], [39.75, 89.25, -29.25]),
        ([40., 1., 5.], [140., 81., 55.], [40., 85., -1.]),
        ([40., 15., 9.], [140., 95., 59.], [40., 89., -15.]),
        ([40., 15., 1.], [140., 95., 51.], [40., 81., -15.]),
        ([40., 29., 5.], [140., 109., 55.], [40., 85., -29.]),
    ];
    let edge_at = |body: &solidcraft_doc::ModelBody, point: [f64; 3]| {
        let hits: Vec<_> = (0..body.body.edge_count())
            .filter(|i| solidcraft_kernel::edge_distance(&body.body, *i, Vec3::from(point)).unwrap().is_some_and(|d| d < 1e-6))
            .collect();
        assert_eq!(hits.len(), 1, "one exact edge at {point:?}");
        hits[0]
    };
    for turn in [false, true] {
        let mut s = box_chamfered_on_every_edge();
        let before = s.model.state();
        let body = before.body("Box").unwrap();
        // Six retained faces and twelve bevels; the bevels meet at the corners without
        // corner faces, and the body has 48 edges.
        assert_eq!(body.body.face_count(), 18);
        let names = solidcraft_doc::naming::edge_names(body);
        assert_eq!(names.len(), 48);
        let edges: Vec<_> = samples.iter().map(|(point, _, _)| edge_at(body, *point)).collect();
        assert_eq!(edges.iter().collect::<std::collections::BTreeSet<_>>().len(), 48, "each edge has its own fixed pick");
        let old_names: Vec<_> = edges.iter().map(|i| names[*i].clone()).collect();
        let params = if turn {
            // XY onto the plane y=80: Z turns onto Y and the plane target moves only
            // along Y. Thus (x,y,z) becomes (x,z+80,-y).
            json!({"bodies": ["Box"], "from_plane": "XY", "to_plane": {"origin": [0, 80, 0], "normal": [0, 1, 0]},
                "flip": true, "name": "Align"})
        } else {
            json!({"bodies": ["Box"], "from": [0, 0, 0], "to": [100, 80, 50], "name": "Align"})
        };
        run(&mut s, "solid.align", params);
        let check = |s: &Session| {
            let state = s.model.state();
            let moved = state.body("Box").unwrap();
            let names = solidcraft_doc::naming::edge_names(moved);
            assert_eq!(names.len(), 48);
            for ((_, translated, turned), name) in samples.iter().zip(&old_names) {
                let at = if turn { *turned } else { *translated };
                assert_eq!(&names[edge_at(moved, at)], name, "face pair at {at:?}, turn={turn}");
            }
        };
        check(&s);
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        check(&cold);
    }
}

#[test]
fn saved_projections_of_a_fully_chamfered_aligned_box_keep_both_old_numberings() {
    let mut s = box_chamfered_on_every_edge();
    run(&mut s, "solid.align", json!({"bodies": ["Box"], "from": [0, 0, 0], "to": [100, 80, 50], "name": "Align"}));
    let align = id(&s, "Align");
    let profile = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 60, "name": "Projection"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Box", "edge": [120, 81, 60]}, {"body": "Box", "edge": [139, 95, 60]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let state = s.model.state();
    let expected = &state.sketch(profile).unwrap().sketch;
    assert_eq!(expected.links.len(), 2);
    assert!(expected.links.iter().all(|link| !link.lost));
    // Align's old output indices are not the input's face names. In particular the
    // reported F3:face:0|F3:face:3 became F3:face:0|F3:face:1 between releases.
    // Exercise those two ordinal forms at the same exact picks, plus the new names,
    // through JSON and a cold open. The second pair is another deliberate permutation;
    // these are synthetic saved links, not a capture of the unavailable issue attachment.
    for pairs in [None, Some([[0, 3], [2, 5]]), Some([[0, 1], [4, 7]])] {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        if let Some(pairs) = pairs {
            let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
            for (link, [a, b]) in sketch.links.iter_mut().zip(pairs) {
                link.edge_name = Some(format!("F{align}:face:{a}|F{align}:face:{b}"));
            }
        }
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection"), None, "{pairs:?}");
        let reopened = cold.model.state();
        let actual = &reopened.sketch(profile).unwrap().sketch;
        assert_eq!(actual.links.len(), 2);
        assert!(actual.links.iter().all(|link| !link.lost), "{pairs:?}");
        assert_eq!(actual.curves, expected.curves, "{pairs:?}");
        assert_eq!(actual.points, expected.points, "{pairs:?}");
        // Recovery must survive another save and open, including the preserved old names.
        let again = crate::session_new(solidcraft_doc::Document::from_json(&cold.doc.to_json()).unwrap());
        assert_eq!(error(&again, "Projection"), None);
        assert!(again.model.state().sketch(profile).unwrap().sketch.links.iter().all(|link| !link.lost));
    }
    // An unrelated feature, an out-of-range face, a vertex shared by several edges,
    // and a point merely near an edge cannot recover an Align ordinal reference.
    for (feature, face, point) in
        [(align + 100, 3, [120., 81., 60.]), (align, 1000, [120., 81., 60.]), (align, 3, [101., 81., 60.]), (align, 3, [120., 81.01, 60.])]
    {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        sketch.links[0].edge_name = Some(format!("F{feature}:face:0|F{feature}:face:{face}"));
        sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Box".into(), at: Vec3::from(point) };
        let cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        assert!(error(&cold, "Projection").is_some(), "{feature}, {face}, {point:?}");
    }
}

#[test]
fn saved_align_ordinals_follow_a_later_move_and_alignment_on_open() {
    for (later_align, picks) in [(false, [[130., 81., 60.], [149., 95., 60.]]), (true, [[130., 86., 60.], [149., 100., 60.]])] {
        let mut s = box_chamfered_on_every_edge();
        run(&mut s, "solid.align", json!({"bodies": ["Box"], "from": [0, 0, 0], "to": [100, 80, 50], "name": "Align"}));
        let align = id(&s, "Align");
        run(&mut s, "solid.move", json!({"bodies": ["Box"], "translate": [10, 0, 0], "copy": false}));
        if later_align {
            run(&mut s, "solid.align", json!({"bodies": ["Box"], "from": [0, 0, 0], "to": [0, 5, 0]}));
        }
        let profile = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 60, "name": "Projection"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Box", "edge": picks[0]}, {"body": "Box", "edge": picks[1]}]}));
        run(&mut s, "sketch.finish", json!({}));
        let state = s.model.state();
        let expected = &state.sketch(profile).unwrap().sketch;
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        assert_eq!(sketch.links.len(), 2);
        for (link, [a, b]) in sketch.links.iter_mut().zip([[0, 3], [2, 5]]) {
            link.edge_name = Some(format!("F{align}:face:{a}|F{align}:face:{b}"));
        }
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection"), None, "later_align={later_align}");
        let reopened = cold.model.state();
        let actual = &reopened.sketch(profile).unwrap().sketch;
        assert_eq!(actual.links.len(), 2);
        assert!(actual.links.iter().all(|link| !link.lost));
        assert_eq!(actual.curves, expected.curves);
        assert_eq!(actual.points, expected.points);
    }
}

#[test]
fn align_ordinals_of_a_missing_body_do_not_recover_on_another_aligned_box() {
    for renamed in [false, true] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Source"}));
        run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
        run(&mut s, "solid.align", json!({"bodies": ["Source", "Other"], "from": [0, 0, 0], "to": [100, 80, 50], "name": "Both"}));
        let align = id(&s, "Both");
        if renamed {
            run(&mut s, "body.rename", json!({"body": "Source", "name": "Renamed"}));
            run(&mut s, "solid.move", json!({"bodies": ["Renamed"], "translate": [30, 0, 0]}));
        } else {
            run(&mut s, "solid.remove", json!({"bodies": ["Source"]}));
        }
        // This was the common vertical edge of the two aligned boxes. Only Other
        // still has an edge here, so an unrestricted fallback would find it uniquely.
        let profile = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Projection"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Other", "edge": [110, 80, 55]}]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        assert_eq!(sketch.links.len(), 1);
        // A saved reference to Source, left after its removal or rename upstream.
        sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Source".into(), at: Vec3::new(110., 80., 55.) };
        sketch.links[0].edge_name = Some(format!("F{align}:face:0|F{align}:face:1"));
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert!(cold.model.state().body("Source").is_none());
        assert!(cold.model.state().body("Other").is_some());
        assert!(error(&cold, "Projection").is_some(), "the other aligned body must not take Source's reference, renamed={renamed}");
    }
}

#[test]
fn align_ordinals_follow_the_saved_bodys_edge_through_a_join() {
    for (moved, source_pick, other_pick) in [(false, [100., 80., 55.], [120., 80., 55.]), (true, [105., 80., 55.], [125., 80., 55.])] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Source"}));
        run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Target"}));
        run(&mut s, "solid.align", json!({"bodies": ["Source", "Target"], "from": [0, 0, 0], "to": [100, 80, 50], "name": "Both"}));
        let align = id(&s, "Both");
        run(&mut s, "solid.combine", json!({"target": "Target", "tools": ["Source"], "operation": "join"}));
        if moved {
            run(&mut s, "solid.move", json!({"bodies": ["Target"], "translate": [5, 0, 0]}));
        }
        let profile = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Projection"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Target", "edge": source_pick}]}));
        run(&mut s, "sketch.finish", json!({}));
        for (point, recovers) in [(source_pick, true), (other_pick, false)] {
            let mut doc = solidcraft_doc::Document::clone(&s.doc);
            let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
            assert_eq!(sketch.links.len(), 1);
            sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Source".into(), at: Vec3::from(point) };
            sketch.links[0].edge_name = Some(format!("F{align}:face:0|F{align}:face:1"));
            let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
            cold.model.no_cache = true;
            cold.refresh();
            assert!(cold.model.state().body("Source").is_none());
            assert_eq!(error(&cold, "Projection").is_none(), recovers, "pick={point:?}, moved={moved}");
            if recovers {
                let state = cold.model.state();
                let actual = &state.sketch(profile).unwrap().sketch;
                assert_eq!(actual.links.len(), 1);
                assert!(!actual.links[0].lost);
                assert!(!actual.curves.is_empty());
            }
        }
    }
}

#[test]
fn align_ordinal_recovery_counts_boundary_edges_before_accepting_a_shared_edge() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Corner"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Corner", "curves": ["l1", "l2"], "distance": 10, "body_name": "Wall"}));
    run(&mut s, "solid.align", json!({"bodies": ["Wall"], "from": [0, 0, 0], "to": [100, 80, 50], "name": "Align"}));
    let align = id(&s, "Align");
    let profile = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Projection"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Wall", "edge": [110, 80, 55]}]}));
    run(&mut s, "sketch.finish", json!({}));
    // The shared edge has two face uses. Its ends also lie on two one-use boundary
    // edges: filtering those out first would incorrectly recover either vertex.
    for (point, recovers) in [([110., 80., 55.], true), ([110., 80., 50.], false), ([110., 80., 60.], false)] {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        assert_eq!(sketch.links.len(), 1);
        sketch.links[0].edge_name = Some(format!("F{align}:face:0|F{align}:face:1"));
        sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Wall".into(), at: Vec3::from(point) };
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection").is_none(), recovers, "pick {point:?}");
        if recovers {
            let state = cold.model.state();
            let sketch = &state.sketch(profile).unwrap().sketch;
            assert_eq!(sketch.links.len(), 1);
            assert!(!sketch.links[0].lost);
            assert!(!sketch.curves.is_empty());
        }
    }
}

/// Replace Face keeps the body's history, as Offset Face does: every face of the result is named
/// exactly, and a sketch takes an attachment on the replaced face (before, no face could: "this
/// face can't keep an attachment") and follows it when the target moves.
#[test]
fn a_sketch_on_a_replaced_face_follows_it() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "top", "expression": "15 mm"}));
    block(&mut s);
    run(&mut s, "solid.replace_face", json!({"faces": [[20, 15, 10]], "target": {"origin": [0, 0, "top"], "normal": [0, 0, 1]}, "name": "Lift"}));
    assert!(names(&s, "Body1").iter().all(|(_, exact)| *exact), "{:?}", names(&s, "Body1"));
    // A side the replacement only stretched takes an attachment too.
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 15, 5]}, "name": "Side"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [20, 15, 15]}, "name": "OnTop"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnTop", "distance": 5, "operation": "join", "name": "Boss"}));
    // The boss stands on the replaced top wherever the circle's centre lands on it.
    let (lo, hi) = {
        let state = s.model.state();
        let b = state.body("Body1").unwrap().mesh().bounds();
        (b.min.z, b.max.z)
    };
    assert!((lo - 0.0).abs() < 1e-6 && (hi - 20.0).abs() < 1e-6, "{lo} {hi}");
    change(&mut s, "top", "18 mm");
    assert_eq!(error(&s, "Boss"), None);
    let hi = s.model.state().body("Body1").unwrap().mesh().bounds().max.z;
    assert!((hi - 23.0).abs() < 1e-6, "the boss follows the top to z = 18: {hi}");
}

#[test]
fn a_sketch_on_a_certified_face_survives_a_fillet_and_a_cut_upstream_of_it() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "h", "name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 3, "name": "Corner"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
    run(&mut s, "sketch.circle.center", json!({"center": [8, 8], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "H", "distance": 20, "operation": "cut", "name": "Hole"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [25, 18, 10]}, "name": "Top"}));
    run(&mut s, "sketch.circle.center", json!({"center": [25, 18], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": 4, "operation": "join", "name": "Peg"}));
    let top = |s: &Session| s.model.state().bodies.iter().map(|b| b.mesh().bounds().max.z).fold(f64::MIN, f64::max);
    assert!((top(&s) - 14.0).abs() < 1e-6);
    let state = s.model.state();
    let body = state.bodies.first().unwrap();
    assert!((0..solidcraft_doc::naming::face_names(body).len()).all(|i| solidcraft_doc::naming::face_name_exact(body, i)));
    change(&mut s, "h", "16 mm");
    for f in ["Corner", "Hole", "Top", "Peg"] {
        assert_eq!(error(&s, f), None, "{f}");
        assert_eq!(warning(&s, f), None, "{f}");
    }
    assert!((top(&s) - 20.0).abs() < 1e-6, "{}", top(&s));
}

/// A blend's seams are those with the faces either side of the edge it replaced and with other
/// blends (a corner patch and its rounds); where a round runs into an end face is not one.
#[test]
fn blend_seams_are_a_rounds_contacts_and_the_blends_beside_it() {
    use solidcraft_doc::naming::{BlendSeamKind, blend_seams};
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "tangent_chain": false}));
    let state = s.model.state();
    let seams = blend_seams(&state.bodies[0]);
    assert_eq!(seams.len(), 2, "the round's two tangent seams, not its two ends: {seams:?}");
    assert!(seams.iter().all(|x| x.kind == BlendSeamKind::Contact && !x.corner), "{seams:?}");

    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10], [20, 30, 10], [40, 30, 5]], "radius": 2, "tangent_chain": false}));
    let state = s.model.state();
    let seams = blend_seams(&state.bodies[0]);
    let contact = seams.iter().filter(|x| x.kind == BlendSeamKind::Contact).count();
    let corner: Vec<_> = seams.iter().filter(|x| x.corner).collect();
    assert_eq!(contact, 6, "each round's two faces: {seams:?}");
    assert_eq!(corner.len(), 3, "the corner patch's seams with the three rounds: {seams:?}");
    assert!(corner.iter().all(|x| x.kind == BlendSeamKind::Blend), "{seams:?}");
}

/// A round along a chain onto an earlier round's end has that round for one of its faces, and
/// that round's own faces are not its own: where it runs into the cylinder the earlier round
/// rolls on, its end face, is no seam of it (a block's arc at a cylinder rounded r2, then the
/// block's top edge with the round's end curve on its side face rounded r1; the earlier round's
/// name holds a `|` of its own, `F3:blend(F1:+z|F2:side)`).
#[test]
fn a_round_of_a_round_s_end_has_no_seam_with_that_round_s_faces() {
    use solidcraft_doc::naming::{blend_seams, face_names};
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 15, "corner": [0, -5, 0], "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "base": [0, 0, 0], "operation": "join", "targets": ["Block"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 15]], "radius": 2}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 5, 15]], "radius": 1}));
    let state = s.model.state();
    let body = &state.bodies[0];
    let names = face_names(body);
    let mesh = body.mesh();
    let sides = |edge: usize| -> Vec<&str> { mesh.edge_faces[edge].iter().filter_map(|f| names.get(*f as usize).map(String::as_str)).collect() };
    let seams = blend_seams(body);
    assert!(!seams.is_empty());
    for seam in &seams {
        let faces = sides(seam.edge);
        if faces.iter().any(|n| n.starts_with("F2:side")) {
            assert!(faces.iter().any(|n| n.starts_with("F3:blend(")), "a seam of the r2 round only: {faces:?}");
        }
    }
}

/// A fillet of a shell's inner corners names those edges. Thinning the wall past the outer
/// round removes them. The fillet must say the names are gone, not blend the seam nearest
/// the old pick, which now sits on the axis of the inner round (#775).
#[test]
fn a_shell_fillet_does_not_follow_a_gone_edge_onto_a_smooth_seam() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-27.5, -40], "p1": [27.5, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 25, "name": "Extrude1"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"radius": 5, "name": "Fillet1", "edges": [[-27.5, -40, 12.5], [27.5, -40, 12.5], [27.5, 40, 12.5], [-27.5, 40, 12.5]]}),
    );
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 25]], "thickness": 5, "direction": "inside", "name": "Shell1"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"radius": 5, "name": "Fillet2", "edges": [[-22.5, 35, 15], [22.5, 35, 15], [22.5, -35, 15], [-22.5, -35, 15]]}),
    );
    assert_eq!(error(&s, "Fillet2"), None);
    let edited = s.execute("timeline.edit", &json!({"feature": "Shell1", "set": {"thickness": "2"}}));
    let message = error(&s, "Fillet2").or_else(|| edited.err().map(|e| e.to_string())).unwrap_or_default();
    assert!(message.contains("no longer exists"), "{message}");
    assert!(!message.contains("smooth edge"), "{message}");
}

/// A chamfer of a pocket's four corners, two of them where the pocket opens through the block's
/// right wall. Moving the pocket inside the block takes it off that wall: both faces of those two
/// corners' names are still there, but no longer meet, and the pocket's moved end took their
/// place. The chamfer keeps four corners, saying so, rather than failing or bevelling the edge
/// the old pick now lies near (the block's top right edge) or a corner where three edges meet.
#[test]
fn a_blend_on_a_cut_moved_off_a_wall_takes_the_corners_that_replaced_its_edges() {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "parameters.add", json!({"name": "pocket_x", "expression": "30 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 10], "p1": [50, 20]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "pocket_x"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "20 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "PocketSketch", "distance": 12, "start_offset": 5, "operation": "cut", "name": "Pocket"}));
    let corners = [[30.0, 10.0, 7.5], [30.0, 20.0, 7.5], [40.0, 10.0, 7.5], [40.0, 20.0, 7.5]];
    run(&mut s, "solid.chamfer", json!({"edges": corners, "distance": 1, "name": "Bevel"}));
    assert_eq!(error(&s, "Bevel"), None);
    let block = id(&s, "Block");
    let names = s.doc.find_feature("Bevel").unwrap().edge_names.clone();
    assert_eq!(names.iter().filter(|n| n.contains(&format!("F{block}:side:l2"))).count(), 2, "{names:?}");

    change(&mut s, "pocket_x", "12 mm");
    assert_eq!(error(&s, "Bevel"), None);
    let w = warning(&s, "Bevel").unwrap_or_default();
    assert!(w.contains("took its place"), "{w}");
    // All four corners of the pocket, now at x = 12 and 32, are bevelled (a concave corner's
    // bevel fills it), and the block's top right edge is not.
    for (x, y) in [(12.2, 10.2), (12.2, 19.8), (31.8, 10.2), (31.8, 19.8)] {
        assert!(solid_at(&s, [x, y, 7.5]), "corner near ({x}, {y}) is bevelled");
    }
    assert!(solid_at(&s, [39.9, 15.0, 9.9]), "the block's top right edge stays sharp");
}

/// The faces `model.faces` lists for `body`: name, whether it is exact, and centroid.
fn listed(s: &mut Session, body: &str) -> Vec<(String, bool, [f64; 3])> {
    let v = run(s, "model.faces", json!({"body": body}));
    let faces = v["faces"].as_array().unwrap_or_else(|| panic!("faces of {body}: {v}"));
    faces
        .iter()
        .map(|f| {
            let c = |k: usize| f["centroid"][k].as_f64().unwrap_or(f64::NAN);
            (f["name"].as_str().unwrap_or_default().to_string(), f["exact"].as_bool() == Some(true), [c(0), c(1), c(2)])
        })
        .collect()
}

/// The face of `faces` whose centroid is within 0.05 of `at`.
fn named_at(faces: &[(String, bool, [f64; 3])], at: [f64; 3]) -> String {
    let near = |c: &[f64; 3]| (0..3).all(|k| (c[k] - at[k]).abs() < 0.05);
    let found: Vec<&String> = faces.iter().filter(|(_, _, c)| near(c)).map(|(n, _, _)| n).collect();
    match found.as_slice() {
        [n] => (*n).clone(),
        _ => panic!("faces at {at:?}: {found:?} in {faces:?}"),
    }
}

/// #1209: an arm with a boss at each end (each boss the radius of the arm's round end under it)
/// and a square cut through one. The arm's round end and the boss over it lie on one cylinder,
/// which SMLib keeps one face, named for the arm's end it began as: every face keeps exact
/// history, so the cut's walls are its own four faces and the boss's outer cylinder keeps its
/// name, through the fillets on the bore's corners too.
#[test]
fn a_cut_through_one_of_two_bosses_names_only_its_own_walls() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let (lo0, lo1) = ([16.54527384497186, -18.318724018148217], [159.66891048662592, -12.425397803491872]);
    let (hi0, hi1) = ([159.66891048662592, 12.425397803491872], [16.54527384497186, 18.318724018148217]);
    let (j0, j1) = ([162.79697152270225, -13.15736982664994], [162.79697152270225, 13.15736982664994]);
    let (k0, k1) = ([11.818299035314524, 19.73139143375053], [11.818299035314524, -19.73139143375053]);
    run(&mut s, "sketch.line", json!({"points": [lo0, lo1]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [159.91576013178314, -18.420317757309917], "start": j0, "end": lo1}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [170.0, 0], "start": j0, "end": j1}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [159.91576013178314, 18.420317757309917], "start": hi0, "end": j1}));
    run(&mut s, "sketch.line", json!({"points": [hi0, hi1]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [16.95668992023388, 28.310257274511628], "start": k0, "end": hi1}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": k0, "end": k1}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [16.95668992023388, -28.310257274511628], "start": lo0, "end": k1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 16, "body_name": "Arm"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 46.0, "height": 22, "base": [0, 0, 0], "operation": "join", "targets": ["Arm"]}));
    // A point on the boss's outer wall, above the arm.
    let wall = |s: &Session| solidcraft_doc::naming::face_names_at(&s.model.state(), &[Vec3::new(-23.0, 0.0, 19.0)]).pop().unwrap_or_default();
    let boss = wall(&s);
    assert!(boss.starts_with("F2:side:a"), "{boss}");
    run(&mut s, "solid.cylinder", json!({"diameter": 30.0, "height": 20, "base": [170.0, 0, 0], "operation": "join", "targets": ["Arm"]}));
    let joined = listed(&mut s, "Arm");
    assert!(joined.iter().all(|(_, exact, _)| *exact), "{joined:?}");
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [6.35, 6.35]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"through_all": true, "operation": "cut", "targets": ["Arm"]}));
    let cut = listed(&mut s, "Arm");
    assert!(cut.iter().all(|(_, exact, _)| *exact), "{cut:?}");
    let walls: Vec<&String> = cut.iter().map(|(n, _, _)| n).filter(|n| n.starts_with("F6:")).collect();
    assert_eq!(walls.len(), 4, "{cut:?}");
    for (at, line) in [([0.0, -6.35, 11.0], "l1"), ([6.35, 0.0, 11.0], "l2"), ([0.0, 6.35, 11.0], "l3"), ([-6.35, 0.0, 11.0], "l4")] {
        assert_eq!(named_at(&cut, at), format!("F6:side:{line}"));
    }
    assert_eq!(wall(&s), boss);
    run(&mut s, "solid.fillet", json!({"edges": [[6.35, 6.35, 10], [-6.35, 6.35, 10], [-6.35, -6.35, 10], [6.35, -6.35, 10]], "radius": 1.5}));
    let filleted = listed(&mut s, "Arm");
    let blends = filleted.iter().filter(|(n, _, _)| n.starts_with("F7:blend(")).count();
    assert_eq!(blends, 4, "{filleted:?}");
    assert_eq!(wall(&s), boss);
}

/// A block 40 x 30 x 10 named `body`, from x = `dx`, with its upright edges rounded (radius 3), and
/// a rim joined to it: a 1 x 2 square swept along its top edges, inside them and half above them
/// (#44164). The path's points are the middles of the four straight edges and of the four arcs,
/// each 3 - 3/√2 from the block's sides. The sweep names the rim's faces along two of the straight
/// edges by their sketch lines; the others have no role and are named from geometry.
fn rimmed_block(s: &mut Session, body: &str, dx: f64) {
    let named = |what: &str| format!("{body} {what}");
    let a = 3.0 - 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    let at = |x: f64, y: f64, z: f64| json!([dx + x, y, z]);
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": at(0.0, 0.0, 0.0), "body_name": body, "name": named("block")}));
    let corners = [at(0.0, 0.0, 5.0), at(40.0, 0.0, 5.0), at(40.0, 30.0, 5.0), at(0.0, 30.0, 5.0)];
    run(s, "solid.fillet", json!({"body": body, "edges": corners, "radius": 3, "name": named("corners")}));
    run(s, "sketch.create", json!({"plane": {"origin": at(20.0, 0.0, 10.0), "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": named("profile")}));
    run(s, "sketch.line", json!({"points": [[0, -1], [1, -1], [1, 1], [0, 1]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    let path = [(20.0, 0.0), (40.0 - a, a), (40.0, 15.0), (40.0 - a, 30.0 - a), (20.0, 30.0), (a, 30.0 - a), (0.0, 15.0), (a, a)];
    let path: Vec<Value> = path.iter().map(|&(x, y)| at(x, y, 10.0)).collect();
    let sweep =
        json!({"sketch": named("profile"), "path_body": body, "path_edges": path, "operation": "join", "targets": [body], "name": named("rim")});
    run(s, "solid.sweep", sweep);
}

/// The features a face name is made of: the numbers after each `F` (`F8:side:l3#[F5:-y]`: 8, 5).
fn made_by(name: &str) -> Vec<u64> {
    name.split('F').skip(1).filter_map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect()
}

/// `name` with the number of each feature it is made of moved on by `by`.
fn renumbered(name: &str, by: u64) -> String {
    let mut parts = name.split('F');
    let mut out = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let number = rest[..digits].parse::<u64>().map(|n| (n + by).to_string()).unwrap_or_default();
        out.push('F');
        out.push_str(&number);
        out.push_str(&rest[digits..]);
    }
    out
}

/// #44164: `Twin` and `Part` are one rimmed block ([`rimmed_block`]) built twice in the same place,
/// `Twin` first, and `Part` never uses `Twin`. The faces of `Part`'s rim that no role names lie on
/// faces of `Twin`'s rim too, but are named after `Part`'s own features, as where `Part` stands
/// alone (its features numbered after `Twin`'s four). Builds before named them after `Twin`'s
/// sweep, and a chamfer on `Part`'s rim failed once `Twin` was deleted. The same with `Twin` moved
/// 0.5 mm along x, where some of their faces still share a plane.
#[test]
fn a_body_built_where_another_stands_names_its_faces_after_its_own_features() {
    let mut alone = crate::session();
    rimmed_block(&mut alone, "Part", 0.0);
    let own = names(&alone, "Part");
    assert!(own.iter().any(|(_, exact)| !exact), "some faces are named from geometry: {own:?}");
    for dx in [0.0, 0.5] {
        let mut s = crate::session();
        rimmed_block(&mut s, "Twin", dx);
        rimmed_block(&mut s, "Part", 0.0);
        let by = id(&s, "Part block") - id(&alone, "Part block");
        let want: Vec<(String, bool)> = own.iter().map(|(n, exact)| (renumbered(n, by), *exact)).collect();
        assert_eq!(names(&s, "Part"), want, "Twin {dx} mm along x");
        let twin = id(&s, "Twin rim");
        assert!(names(&s, "Part").iter().all(|(n, _)| made_by(n).iter().all(|f| *f > twin)), "Twin {dx} mm along x");
        let edges = json!([[20, 0, 11], [40, 15, 11], [20, 30, 11], [0, 15, 11]]);
        run(&mut s, "solid.chamfer", json!({"body": "Part", "edges": edges, "distance": 0.3, "name": "Part chamfer"}));
        run(&mut s, "timeline.delete", json!({"features": ["Twin rim", "Twin profile", "Twin corners", "Twin block"]}));
        assert_eq!(error(&s, "Part chamfer"), None, "Twin {dx} mm along x");
    }
}

/// #44164: `twin-rim-chamfer-0.76.0.sc`, saved by SolidCraft 0.76.0, is `Twin` and `Part` of the test
/// above in the same place, with a 0.3 chamfer on the outer top edge of `Part`'s rim, picked on its
/// four straight pieces (the points of the issue's steps), and a 0.2 one on its inner top edge, picked
/// on its straight piece along -x; each runs on round the arcs. `Copy` is that inner chamfer's face
/// along -x, copied (Offset Surface at 0). 0.76.0 named fourteen faces of `Part`'s rim after `Twin`'s
/// sweep (`F4`), and the steps hold such names: the outer chamfer two by their numbers
/// (`F4:face:23`), the inner one a role `Twin`'s sweep gave (`F4:end#1`), the copy its chamfer's face
/// by that edge (`F10:blend(F4:end#1|F4:face:27)`). Built again, those faces are named after
/// `Part`'s own sweep (`F8`), and they, and the chamfer's faces made of them, answer to the names
/// they had while `Twin` is there: every step finds what it was saved with.
#[test]
fn steps_saved_on_faces_named_after_another_body_keep_their_faces() {
    // `Part`: the block's plan A0 = 40 x 30 - (4 - π) 3² (corners of radius 3), 10 high, and the
    // rim's band 1 mm above it, A0 - A1 with A1 = 38 x 28 - (4 - π) 2² (the outline drawn 1 mm in),
    // less each chamfer's triangle along the straight 2 (34 + 24) mm and, by Pappus, round the four
    // quarter arcs at its centre's distance from theirs: 0.3 x 0.3 / 2 at 3 - 0.1 for the outer top
    // edge, 0.2 x 0.2 / 2 at 2 + 0.2 / 3 for the inner one.
    // 10 A0 + (A0 - A1) - 0.045 (116 + 2π 2.9) - 0.02 (116 + 2π (2 + 0.2 / 3)) = 12045.8316414 mm³.
    const PART_MM3: f64 = 12045.831641415747;
    // `Copy`: the inner chamfer's face along the straight -x side, 0.2 √2 wide and 30 - 2 x 3 long.
    const COPY_MM2: f64 = 6.788225099390857;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/twin-rim-chamfer-0.76.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = |s: &Session, step: &str| s.doc.features.iter().find(|f| f.name == step).unwrap().clone();
    let outer = saved(&s, "Part chamfer").edge_names;
    assert_eq!(outer.iter().filter(|n| n.starts_with("F4:")).count(), 2, "{outer:?}");
    assert_eq!(saved(&s, "Inner chamfer").edge_names, ["F4:end#1|F4:face:27"]);
    assert_eq!(saved(&s, "Copied").face_names, ["F10:blend(F4:end#1|F4:face:27)"]);
    let measured = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Part", "Copy"]}));
        (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][1]["area_mm2"].as_f64().unwrap())
    };
    let as_saved = measured(&mut s);
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let twin = id(&s, "Twin rim");
    let rebuilt = names(&s, "Part");
    assert!(rebuilt.iter().all(|(n, _)| made_by(n).iter().all(|f| *f > twin)), "{rebuilt:?}");
    for (when, (part, copy)) in [("as saved", as_saved), ("built again", measured(&mut s))] {
        assert!((part - PART_MM3).abs() < 1e-9 * PART_MM3, "{when}: Part is {part} mm³");
        assert!((copy - COPY_MM2).abs() < 1e-9 * COPY_MM2, "{when}: Copy is {copy} mm²");
    }
}

/// #44164: `twin-rim-joined-0.79.0.sc`, saved by SolidCraft 0.79.0, is `Twin` and `Part` of the test
/// above with `Part` moved 60 mm along x, a 40 x 10 x `h` box between them, and the three joined into
/// `Twin`. The joined body then has a 0.3 chamfer on the outer top edge of the rim that was `Part`'s
/// and a 0.2 one on the inner top edge of `Twin`'s own rim. 0.79.0 named faces of both rims after
/// `Twin`'s sweep, so in the joined body it told them apart by the faces around them
/// (`F4:face:23#[F5:+x]`), and the chamfer holds such names. The faces that were `Part`'s answer to
/// those names, not to the bare ones `Twin`'s faces have: with `h` changed, both chamfers find the
/// edges they were picked on.
#[test]
fn steps_saved_on_two_joined_bodies_with_one_name_keep_their_faces() {
    // Two rimmed blocks of the test above before their chamfers, 10 A0 + (A0 - A1) each, the box's
    // 20 x 10 x `h` between them, less the outer chamfer once and the inner one once:
    // 2 (11 A0 - A1) + 200 h - 0.045 (116 + 2π 2.9) - 0.02 (116 + 2π (2 + 0.2 / 3)).
    const LESS_BOX_MM3: f64 = 24100.28294350678;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/twin-rim-joined-0.79.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = |s: &Session, step: &str| s.doc.features.iter().find(|f| f.name == step).unwrap().edge_names.clone();
    let outer = saved(&s, "Part chamfer");
    assert!(outer.iter().any(|n| n.contains("F4:face:") && n.contains("#[F5:")), "{outer:?}");
    for h in [5.0, 4.0] {
        run(&mut s, "parameters.change", json!({"name": "h", "expression": format!("{h} mm")}));
        run(&mut s, "timeline.compute_all", json!({}));
        for step in ["Part chamfer", "Twin chamfer"] {
            assert_eq!(error(&s, step), None, "h = {h}");
        }
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Twin"]}));
        let (got, want) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), LESS_BOX_MM3 + 200.0 * h);
        assert!((got - want).abs() < 1e-9 * want, "h = {h}: {got} mm³, not {want}");
    }
}

/// #44164: a Coil, `Body1`, patterned twice along x as new bodies. Its wire is a face no role names
/// (`F1:face:0`), so each copy's is named from geometry: after the face of the Coil it is a copy of,
/// moved back, with the copy's place in the pattern (`F1:face:0@F2.1`), as every face of a copy is.
/// The Coil is what the copies were made from, though they were not cut from it nor joined to it.
#[test]
fn copies_of_a_coil_are_named_after_its_faces() {
    let mut s = crate::session();
    run(&mut s, "solid.coil", json!({"diameter": 10, "revolutions": 2, "height": 10, "section_size": 1, "name": "Coil"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Coil"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Row"}));
    let coil = names(&s, "Body1");
    assert!(coil.iter().any(|(_, exact)| !exact), "a face of the Coil is named from geometry: {coil:?}");
    let row = id(&s, "Row");
    for (k, copy) in ["Body2", "Body3"].into_iter().enumerate() {
        let want: Vec<String> = coil.iter().map(|(n, _)| format!("{n}@F{row}.{}", k + 1)).collect();
        let got: Vec<String> = names(&s, copy).into_iter().map(|(n, _)| n).collect();
        assert_eq!(got, want, "{copy}");
    }
}

/// A surface body `name`, standing on a line across the block at x, from y -10 to 50.
fn standing_sheet(s: &mut Session, name: &str, x: f64) {
    let line = format!("{name} line");
    run(s, "sketch.create", json!({"plane": "XY", "name": line}));
    run(s, "sketch.line", json!({"points": [[x, -10], [x, 50]], "ids": ["l1"]}));
    run(s, "sketch.finish", json!({}));
    let sheet = json!({"sketch": line, "curves": ["l1"], "distance": 120, "direction": "symmetric", "body_name": name, "name": name});
    run(s, "surface.extrude", sheet);
}

/// A 100 x 40 x 30 block split at x = 60 by the surface body `Sheet`, whole, by its picked face or by that
/// face extended. The faces the split cuts come from no face of the block: they are named after the face
/// of `Sheet` they lie on, never after `Twin`, which stands in the same place and the split does not use.
/// So a step on one stays on it when the block is changed before the split in a way that gives its faces
/// other numbers, and when `Twin` is deleted.
#[test]
fn a_face_a_surface_body_cut_is_named_after_it_and_keeps_its_steps() {
    for sheet in ["body", "faces", "extended"] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 30, "body_name": "Block", "name": "Base"}));
        standing_sheet(&mut s, "Twin", 60.0);
        standing_sheet(&mut s, "Sheet", 60.0);
        let mut split = json!({"body": "Block", "tool": {"body": "Sheet", "point": [60, 20, 1]}, "keep_name_at": [10, 20, 15], "name": "Split"});
        if sheet != "extended" {
            split["tool_sheet"] = json!(sheet);
        }
        run(&mut s, "solid.split_body", split);
        let cut = format!("F{}:side:l1", id(&s, "Sheet"));
        for piece in ["Block", "Block (1)"] {
            let named = listed(&mut s, piece).into_iter().filter(|(_, _, c)| (c[0] - 60.0).abs() < 1e-6);
            assert_eq!(named.map(|(name, ..)| name).collect::<Vec<_>>(), [cut.as_str()], "{sheet}: {piece}");
        }
        run(&mut s, "solid.offset_face", json!({"faces": [[60, 20, 15]], "body": "Block", "distance": -2, "name": "Push"}));
        // 58 x 40 x 30.
        assert!(has_volume(&s, "Block", 69_600.0), "{sheet}: {}", volume_of(&s, "Block"));
        run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
        run(&mut s, "solid.box", json!({"corner": [20, 0, 25], "length": 60, "width": 5, "height": 10, "operation": "cut", "name": "Notch"}));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        // Less the notch's 38 x 5 x 5 up to the pushed face.
        let less = 69_600.0 - 950.0;
        assert_eq!(error(&s, "Push"), None, "{sheet}: with the notch");
        assert!(has_volume(&s, "Block", less), "{sheet}, with the notch: {}", volume_of(&s, "Block"));
        run(&mut s, "timeline.delete", json!({"features": ["Twin", "Twin line"]}));
        assert_eq!(error(&s, "Push"), None, "{sheet}: without Twin");
        assert!(has_volume(&s, "Block", less), "{sheet}, without Twin: {}", volume_of(&s, "Block"));
    }
}

/// Steps on a face a surface body cut, in `s`, and their edits: a Press Pull, an Offset Face, a Draft or a
/// Shell on the face at x = 60 of the piece `Block`.
const STEPS_ON_THE_CUT: [(&str, &str); 4] = [
    ("solid.press_pull", r#"{"face": [60, 20, 15], "face_body": "Block", "distance": -2}"#),
    ("solid.offset_face", r#"{"faces": [[60, 20, 15]], "body": "Block", "distance": -2}"#),
    ("solid.draft", r#"{"faces": [[60, 20, 15]], "body": "Block", "neutral": "XY", "angle": 5}"#),
    ("solid.shell", r#"{"faces": [[60, 20, 15]], "body": "Block", "thickness": 2}"#),
];

/// A step on a face a surface body cut stays there through an edit of the block before the split: a hole
/// beside the cut, a notch in the cut face, a round away from it and one that runs across it. The result is
/// the one of a design built with that change from the start.
#[test]
fn steps_on_a_face_a_surface_body_cut_survive_edits_before_the_split() {
    let edits = [
        ("solid.box", r#"{"corner": [5, 5, -5], "length": 10, "width": 10, "height": 50, "operation": "cut"}"#),
        ("solid.box", r#"{"corner": [20, 0, 25], "length": 60, "width": 5, "height": 10, "operation": "cut"}"#),
        ("solid.fillet", r#"{"edges": [[0, 0, 15]], "radius": 3}"#),
        ("solid.fillet", r#"{"edges": [[50, 0, 30]], "radius": 3}"#),
    ];
    let parsed = |p: &str| serde_json::from_str::<Value>(p).unwrap();
    let build = |edit: Option<(&str, &str)>, (step, params): (&str, &str)| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 30, "body_name": "Block", "name": "Base"}));
        if let Some((command, edit)) = edit {
            run(&mut s, command, parsed(edit));
        }
        standing_sheet(&mut s, "Sheet", 60.0);
        let tool = json!({"body": "Sheet", "point": [60, 20, 1]});
        run(&mut s, "solid.split_body", json!({"body": "Block", "tool": tool, "tool_sheet": "body", "keep_name_at": [10, 20, 2], "name": "Split"}));
        run(&mut s, step, parsed(params));
        s
    };
    for step in STEPS_ON_THE_CUT {
        for edit in edits {
            let mut s = build(None, step);
            let before = volume_of(&s, "Block");
            run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
            run(&mut s, edit.0, parsed(edit.1));
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{step:?} after {edit:?}: {:?}", s.model.results);
            let want = volume_of(&build(Some(edit), step), "Block");
            assert!((want - before).abs() > 1.0 && has_volume(&s, "Block", want), "{step:?} after {edit:?}: {}, want {want}", volume_of(&s, "Block"));
        }
    }
}

/// A surface body `sheet` in a component `part` of its own, standing 120 high on the line through `points`
/// (`l1`, `l2`, ...) there.
fn sheet_in_a_component(s: &mut Session, part: &str, sheet: &str, points: &[[i32; 2]]) {
    let ids: Vec<String> = (1..points.len()).map(|k| format!("l{k}")).collect();
    let line = format!("{sheet} line");
    run(s, "component.create", json!({"name": part}));
    run(s, "sketch.create", json!({"plane": "XY", "name": line}));
    run(s, "sketch.line", json!({"points": points, "ids": ids}));
    run(s, "sketch.finish", json!({}));
    let params = json!({"sketch": line, "curves": ids, "distance": 120, "direction": "symmetric", "body_name": sheet, "name": sheet});
    run(s, "surface.extrude", params);
    run(s, "component.activate", json!({"component": 0}));
}

/// A 100 x 40 x 30 block.
fn base_block() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 30, "body_name": "Block", "name": "Base"}));
    s
}

/// [`base_block`] split by a U-shaped surface body of the component "Cutter", drawn with its walls at
/// x = `at` and `at` + 30 there and the component moved by `moved` along x. The piece with `keep` in it
/// keeps the name "Block".
fn cut_from_another_component(at: i32, moved: i32, keep: i32) -> Session {
    let mut s = base_block();
    sheet_in_a_component(&mut s, "Cutter", "Sheet", &[[at, -10], [at, 60], [at + 30, 60], [at + 30, -10]]);
    if moved != 0 {
        move_cutter(&mut s, moved);
    }
    let params = json!({"body": "Block", "tool": {"body": "Sheet", "point": [at + moved, 20, 1]}, "tool_sheet": "body", "keep_name_at": [keep, 20, 2], "name": "Split"});
    run(&mut s, "solid.split_body", params);
    s
}

fn move_cutter(s: &mut Session, by: i32) {
    run(s, "occurrence.move", json!({"occurrence": "Cutter:1", "space": "world", "translate": [by, 0, 0], "capture": true, "move_grounded": true}));
}

/// Each face of the pieces of the block that the surface body `sheet` is named for: its x and the wall.
fn walls_of(s: &mut Session, pieces: &[&str], sheet: &str) -> Vec<(i64, String)> {
    let of = format!("F{}:side:", id(s, sheet));
    let mut found: Vec<(i64, String)> = Vec::new();
    for piece in pieces {
        let faces = listed(s, piece);
        found.extend(faces.iter().filter_map(|(name, _, c)| Some((c[0].round() as i64, name.strip_prefix(&of)?.to_string()))));
    }
    found.sort();
    found
}

fn walls(want: &[(i64, &str)]) -> Vec<(i64, String)> {
    want.iter().map(|(x, wall)| (*x, wall.to_string())).collect()
}

/// A surface body whose component was turned as well as moved names the faces of all three pieces it makes.
/// So do two surface bodies of two components in one split, where the second cuts what the first left.
#[test]
fn faces_cut_from_turned_components_and_by_two_tools_are_named_after_their_own_walls() {
    let mut s = base_block();
    // A quarter turn about z and a move of 10 put the walls at x = 60 and 90.
    sheet_in_a_component(&mut s, "Cutter", "Sheet", &[[-10, -50], [60, -50], [60, -80], [-10, -80]]);
    run(&mut s, "occurrence.move", json!({"occurrence": "Cutter:1", "axis": [0, 0, 1], "angle": "90 deg", "capture": true, "move_grounded": true}));
    move_cutter(&mut s, 10);
    let split = |more: Value| json!({"body": "Block", "tool": {"body": "Sheet", "point": [60, 20, 1]}, "tool_sheet": "body", "tool_bodies": more, "keep_name_at": [45, 20, 2], "name": "Split"});
    run(&mut s, "solid.split_body", split(json!([])));
    let both_sides = walls(&[(60, "l1"), (60, "l1"), (90, "l3"), (90, "l3")]);
    assert_eq!(walls_of(&mut s, &["Block", "Block (1)", "Block (2)"], "Sheet"), both_sides);
    run(&mut s, "edit.undo", json!({}));
    sheet_in_a_component(&mut s, "Other", "Flat", &[[10, -10], [10, 50]]);
    run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [20, 0, 0], "capture": true, "move_grounded": true}));
    run(&mut s, "solid.split_body", split(json!(["Flat"])));
    let pieces = ["Block", "Block (1)", "Block (2)", "Block (3)"];
    assert_eq!(walls_of(&mut s, &pieces, "Sheet"), both_sides);
    assert_eq!(walls_of(&mut s, &pieces, "Flat"), walls(&[(30, "l1"), (30, "l1")]));
}

/// The names stay when the piece is renamed, and when the design is saved and opened again.
#[test]
fn faces_cut_from_a_moved_component_keep_their_names_on_a_renamed_and_saved_body() {
    let mut s = cut_from_another_component(30, 30, 75);
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Middle"}));
    let want = walls(&[(60, "l1"), (90, "l3")]);
    assert_eq!(walls_of(&mut s, &["Middle"], "Sheet"), want);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("renamed.sc");
    run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(walls_of(&mut opened, &["Middle"], "Sheet"), want);
    run(&mut opened, "timeline.compute_all", json!({}));
    assert_eq!(walls_of(&mut opened, &["Middle"], "Sheet"), want);
}

/// A block with an offset of its own (older designs have them) is cut where it is shown, and every piece's
/// faces are named after the walls that cut them.
#[test]
fn a_block_with_an_offset_of_its_own_is_named_after_the_walls_that_cut_it() {
    let mut s = base_block();
    let mut along = solidcraft_doc::IDENTITY;
    along[3][0] = 10.0;
    s.doc_mut().body_offsets.insert("Block".into(), along);
    s.refresh();
    sheet_in_a_component(&mut s, "Cutter", "Sheet", &[[30, -10], [30, 60], [60, 60], [60, -10]]);
    move_cutter(&mut s, 30);
    run(&mut s, "solid.split_body", json!({"body": "Block", "tool": {"body": "Sheet", "point": [60, 20, 1]}, "tool_sheet": "body", "name": "Split"}));
    let mut by_piece: Vec<Vec<String>> = Vec::new();
    for piece in ["Block", "Block (1)", "Block (2)"] {
        by_piece.push(walls_of(&mut s, &[piece], "Sheet").into_iter().map(|(_, wall)| wall).collect());
    }
    // The block stands from x = 10 to 110: each piece stays where it was cut from it.
    let world = s.world_state().unwrap();
    let mut spans: Vec<(i64, i64)> = ["Block", "Block (1)", "Block (2)"]
        .iter()
        .map(|piece| world.body(piece).unwrap().mesh().bounds())
        .map(|b| (b.min.x.round() as i64, b.max.x.round() as i64))
        .collect();
    spans.sort();
    assert_eq!(spans, [(10, 60), (60, 90), (90, 110)]);
    by_piece.iter_mut().for_each(|walls| walls.sort());
    by_piece.sort();
    assert_eq!(by_piece, [vec!["l1"], vec!["l1", "l3"], vec!["l3"]]);
}

/// A round on an edge of a cut face goes with the face when the cutting body's component moves again.
#[test]
fn a_round_on_a_face_cut_from_a_moved_component_follows_it() {
    let mut s = cut_from_another_component(30, 30, 45);
    run(&mut s, "solid.fillet", json!({"edges": [[60, 20, 30]], "body": "Block", "radius": 2, "name": "Round"}));
    move_cutter(&mut s, -30);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let faces = listed(&mut s, "Block");
    let height = |x: f64| faces.iter().filter(|(_, _, c)| (c[0] - x).abs() < 1e-6).map(|(_, _, c)| c[2]).collect::<Vec<_>>();
    let (rounded, whole) = (height(30.0), height(60.0));
    assert!(rounded.len() == 1 && (rounded[0] - 14.0).abs() < 1e-6, "{faces:?}");
    assert!(whole.len() == 1 && (whole[0] - 15.0).abs() < 1e-6, "{faces:?}");
}

/// The two faces a surface body of a moved component cuts into a block are named after the walls that
/// cut them, as they are where the component was not moved.
#[test]
fn faces_cut_by_a_surface_body_of_a_moved_component_are_named_after_it() {
    for (at, moved) in [(60, 0), (30, 30), (20, 40)] {
        let mut s = cut_from_another_component(at, moved, 75);
        let sheet = id(&s, "Sheet");
        let faces = listed(&mut s, "Block");
        for (wall, x) in [("l1", 60.0), ("l3", 90.0)] {
            let face = faces.iter().find(|(_, _, c)| (c[0] - x).abs() < 1e-6).unwrap_or_else(|| panic!("no face at {x}: {faces:?}"));
            assert_eq!(face.0, format!("F{sheet}:side:{wall}"), "walls at {at}, moved by {moved}: {faces:?}");
        }
    }
}

/// A push on the wall `l1` cut stays on it when the component of the cutting body is moved by the
/// distance between its walls, which puts the other wall where this one was.
#[test]
fn a_step_on_a_cut_face_follows_the_moved_component_of_the_cutting_body() {
    let mut s = cut_from_another_component(60, 0, 45);
    run(&mut s, "solid.offset_face", json!({"faces": [[60, 20, 15]], "body": "Block", "distance": -2, "name": "Push"}));
    assert!(has_volume(&s, "Block", 58.0 * 1200.0), "{}", volume_of(&s, "Block"));
    move_cutter(&mut s, -30);
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let faces = listed(&mut s, "Block");
    let at = |x: f64| faces.iter().any(|(_, _, c)| (c[0] - x).abs() < 1e-6);
    assert!(at(32.0) && at(60.0), "{faces:?}");
    run(&mut s, "edit.undo", json!({}));
    let faces = listed(&mut s, "Block");
    let at = |x: f64| faces.iter().any(|(_, _, c)| (c[0] - x).abs() < 1e-6);
    assert!(at(58.0) && at(0.0), "after undo: {faces:?}");
}

/// A push on a face cut by a surface body of a moved component keeps it when a notch before the split
/// gives the faces other numbers.
#[test]
fn a_step_on_a_face_cut_from_a_moved_component_stays_through_an_edit() {
    let mut s = cut_from_another_component(20, 40, 45);
    run(&mut s, "solid.offset_face", json!({"faces": [[60, 20, 15]], "body": "Block", "distance": -2, "name": "Push"}));
    notch_before_the_split(&mut s);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // The notch takes 38 x 5 x 5 off the piece.
    assert!(has_volume(&s, "Block", 58.0 * 1200.0 - 950.0), "{}", volume_of(&s, "Block"));
}

/// The start face of a body swept with a tool of a moved component is named after the tool's face, as it
/// is where the component was not moved.
#[test]
fn a_solid_sweep_names_its_start_after_the_tool_of_a_moved_component() {
    let swept = |at: i32, moved: i32| {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Cutter"}));
        run(&mut s, "solid.box", json!({"corner": [at, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Tool", "name": "Tool"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        if moved != 0 {
            move_cutter(&mut s, moved);
        }
        run(
            &mut s,
            "solid.solid_sweep",
            json!({"tool": "Tool", "motion": "slide", "direction": [1, 0, 0], "distance": 50, "operation": "new", "body_name": "Swept", "name": "Sweep"}),
        );
        let mut faces: Vec<String> = listed(&mut s, "Swept").into_iter().map(|(name, _, _)| name).collect();
        faces.sort();
        faces
    };
    let want = swept(40, 0);
    assert!(want.iter().any(|name| name.ends_with(":-x")), "{want:?}");
    assert_eq!(swept(10, 30), want);
}

fn notch_before_the_split(s: &mut Session) {
    run(s, "timeline.rollback", json!({"feature": "Base"}));
    run(s, "solid.box", json!({"corner": [20, 0, 25], "length": 60, "width": 5, "height": 10, "operation": "cut", "name": "Notch"}));
    run(s, "timeline.rollback", json!({"position": "end"}));
}

/// `moved-cutter-faces-0.79.0.sc`, saved by SolidCraft 0.79.0: the middle piece, x 60 to 90, of a block
/// split by a surface body whose component was moved by 30, the distance between its walls. `Push`
/// moves the face at 60 in by 2. 0.79.0 named that face after the wall at 90, the name the face there has
/// in a design made now: the old one keeps its names, so the step stays on its face.
#[test]
fn a_step_saved_by_0_79_0_on_a_face_cut_from_a_moved_component_stays_there() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/moved-cutter-faces-0.79.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let wrong = format!("F{}:side:l3", id(&s, "Sheet"));
    assert_eq!(s.doc.features.iter().find(|f| f.name == "Push").unwrap().face_names, [wrong.as_str()]);
    let check = |s: &mut Session, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let faces = listed(s, "Block");
        let at = |x: f64| faces.iter().any(|(_, _, c)| (c[0] - x).abs() < 1e-6);
        assert!(at(62.0) && at(90.0), "{when}: {faces:?}");
    };
    // Every name as 0.79.0 lists it: the face at 60 of both pieces after the wall at 90, the one at 90 by
    // its number.
    let names = [
        ("Block", ["F1:-z", "F6:face:1", "F1:+z", "F1:+y", "F5:side:l3", "F1:-y"]),
        ("Block (1)", ["F1:+x", "F1:+z", "F1:+y", "F1:-y", "F1:-z", "F6:face:5"]),
        ("Block (2)", ["F1:-z", "F1:-x", "F1:-y", "F5:side:l3", "F1:+y", "F1:+z"]),
    ];
    let same_names = |s: &mut Session, when: &str| {
        for (piece, mut want) in names {
            let mut now: Vec<String> = listed(s, piece).into_iter().map(|(name, _, _)| name).collect();
            now.sort();
            want.sort();
            assert_eq!(now, want, "{piece} {when}");
        }
    };
    check(&mut s, "as saved");
    same_names(&mut s, "as saved");
    run(&mut s, "timeline.compute_all", json!({}));
    check(&mut s, "built again");
    same_names(&mut s, "built again");
    notch_before_the_split(&mut s);
    check(&mut s, "with a notch");
    // Split again by a new surface body of that component, it stays a split of an older design.
    let cutter = s.doc.components.iter().find(|c| c.name == "Cutter").unwrap().id;
    run(&mut s, "component.activate", json!({"component": cutter}));
    run(&mut s, "timeline.rollback", json!({"feature": "Sheet"}));
    run(
        &mut s,
        "surface.extrude",
        json!({"sketch": "Line", "curves": ["l1", "l2", "l3"], "distance": 140, "direction": "symmetric", "body_name": "Again", "name": "Again"}),
    );
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let params = json!({"body": "Block", "tool": {"body": "Again", "point": [60, 20, 1]}, "tool_sheet": "body", "keep_name_at": [75, 20, 2]});
    run(&mut s, "timeline.redefine", json!({"feature": "Split", "command": "solid.split_body", "params": params}));
    let split = s.doc.features.iter().find(|f| f.name == "Split").unwrap();
    assert!(!split.tool_faces_where_placed, "{split:?}");
}

/// The parameters of [`cut_from_another_component`]'s `Split` with its walls at 60 and 90, for making it again.
fn split_at_60() -> Value {
    json!({"body": "Block", "tool": {"body": "Sheet", "point": [60, 20, 1]}, "tool_sheet": "body", "keep_name_at": [75, 20, 2], "name": "Split"})
}

/// Goes back in front of `Split`, deletes it, runs `between` there, makes it again and goes to the end.
fn split_again(s: &mut Session, between: impl FnOnce(&mut Session)) {
    run(s, "timeline.rollback", json!({"feature": "Split"}));
    run(s, "timeline.delete", json!({"feature": "Split"}));
    between(s);
    let params = split_at_60();
    run(s, "solid.split_body", params);
    run(s, "timeline.rollback", json!({"position": "end"}));
}

/// Whether `Split` names its faces after the tool where that stands, as one made now does.
fn names_where_placed(s: &Session) -> bool {
    s.doc.features.iter().find(|f| f.name == "Split").unwrap().tool_faces_where_placed
}

/// Where along x the faces of the block's piece across x lie.
fn walls_at(s: &mut Session) -> Vec<f64> {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let mut at: Vec<f64> = listed(s, "Block").into_iter().map(|(_, _, c)| (c[0] * 1e6).round() / 1e6).collect();
    at.sort_by(f64::total_cmp);
    vec![at[0], at[at.len() - 1]]
}

/// The box the block is made of, `height` high.
fn block_this_high(s: &mut Session, height: i32) {
    let params = json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": height, "body_name": "Block"});
    run(s, "timeline.redefine", json!({"feature": "Base", "command": "solid.box", "params": params}));
}

/// The split of `moved-cutter-faces-0.79.0.sc` deleted and made again: `Push` holds the name the old split
/// gave the face at 60, which a split made now gives the wall at 90. The new one names its faces as the old
/// one did, so the step stays on its face, as it does in 0.79.0, through undo and redo too.
#[test]
fn a_split_made_again_in_an_older_design_keeps_the_later_step_on_its_face() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/moved-cutter-faces-0.79.0.sc");
    // Also where the block is lower by then, and the place `Push` was picked at is on no face.
    for height in [30, 10] {
        let mut s = crate::session();
        run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
        split_again(&mut s, |s| {
            if height != 30 {
                block_this_high(s, height);
            }
        });
        assert!(!names_where_placed(&s), "{height}");
        assert_eq!(walls_at(&mut s), [62.0, 90.0], "{height}");
        let mut undone = 0;
        while s.doc.features.iter().any(|f| f.name == "Split") {
            run(&mut s, "edit.undo", json!({}));
            undone += 1;
        }
        (0..undone).for_each(|_| drop(run(&mut s, "edit.redo", json!({}))));
        assert!(!names_where_placed(&s), "after undo and redo: {height}");
        assert_eq!(walls_at(&mut s), [62.0, 90.0], "after undo and redo: {height}");
    }
}

/// In a design made now the later step means the new names: a split made again has them too, also where the
/// block is lower by then. So does one that no step comes after.
#[test]
fn a_split_made_again_in_a_design_made_now_keeps_the_later_step_on_its_face() {
    for height in [30, 10] {
        let mut s = cut_from_another_component(30, 30, 75);
        run(&mut s, "solid.offset_face", json!({"faces": [[60, 20, 15]], "body": "Block", "distance": -2, "name": "Push"}));
        assert_eq!(walls_at(&mut s), [62.0, 90.0]);
        split_again(&mut s, |s| {
            if height != 30 {
                block_this_high(s, height);
            }
        });
        assert!(names_where_placed(&s), "{height}");
        assert_eq!(walls_at(&mut s), [62.0, 90.0], "{height}");
    }
    let mut s = cut_from_another_component(30, 30, 75);
    split_again(&mut s, |_| {});
    assert!(names_where_placed(&s));
}

/// What is no step keeps its face too: a named joint origin, a coloured face and a kept measurement of an
/// older design, all on the wall at 60. One undo takes the new split back and nothing else.
#[test]
fn a_split_made_again_keeps_joint_origins_colours_and_measurements_on_their_face() {
    for older in [true, false] {
        let mut s = cut_from_another_component(30, 30, 75);
        let split = id(&s, "Split");
        s.doc_mut().feature_mut(split).unwrap().tool_faces_where_placed = !older;
        s.refresh();
        run(&mut s, "joint.origin", json!({"name": "Mount", "occurrence": 0, "face": [60, 20, 15]}));
        run(&mut s, "appearance.assign", json!({"body": "Block", "faces": [[60, 20, 15]], "color": "#ff0000"}));
        run(&mut s, "solid.box", json!({"corner": [-20, 0, 0], "length": 10, "width": 40, "height": 30, "operation": "new", "body_name": "Mark"}));
        let items = json!([{"type": "face", "body": "Mark", "at": [-10, 20, 15]}, {"type": "face", "body": "Block", "at": [60, 20, 15]}]);
        run(&mut s, "measurement.add", json!({"value": "distance", "items": items}));
        let origin_at = |s: &Session| {
            let frame = s.doc.origin_world(&s.model.state(), &s.doc.assembly.origins[0].origin).unwrap();
            solidcraft_doc::apply_point(&frame, Vec3::ZERO).x
        };
        let red_at = |s: &Session| {
            let st = s.model.state();
            let body = st.body("Block").unwrap();
            let red: Vec<usize> = s.doc.face_colors(body).into_iter().map(|(face, _)| face).collect();
            assert_eq!(red.len(), 1);
            body.joint_faces().unwrap()[red[0]].centroid.x
        };
        let stays = |s: &mut Session, when: &str| {
            let list = run(s, "measurement.list", json!({}));
            let mm = list["measurements"][0]["mm"].as_f64().unwrap_or(f64::NAN);
            let at = [origin_at(s), red_at(s), mm - 10.0];
            assert!(at.iter().all(|x| (x - 60.0).abs() < 1e-6), "older: {older}, {when}: {at:?}, {list}");
        };
        stays(&mut s, "at first");
        run(&mut s, "timeline.delete", json!({"feature": "Split"}));
        let params = split_at_60();
        run(&mut s, "solid.split_body", params);
        assert_eq!(names_where_placed(&s), !older);
        stays(&mut s, "made again");
        let steps = s.doc.features.len();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.features.len(), steps - 1);
        assert!(s.doc.features.iter().any(|f| f.name == "Sheet") && !s.doc.features.iter().any(|f| f.name == "Split"));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(names_where_placed(&s), !older);
        stays(&mut s, "after undo and redo");
    }
}

/// A drawing dimension saves no place. Where nothing else uses the cut, the value it last read says which face
/// it means, also from the file: 70 from the block beside it to the wall at 60, not 100 to the one at 90.
#[test]
fn a_split_made_again_keeps_a_drawing_dimension_on_its_face() {
    for (older, opened) in [(true, false), (true, true), (false, false)] {
        let mut s = cut_from_another_component(30, 30, 75);
        let split = id(&s, "Split");
        s.doc_mut().feature_mut(split).unwrap().tool_faces_where_placed = !older;
        s.refresh();
        run(&mut s, "solid.box", json!({"corner": [-20, 0, 0], "length": 10, "width": 40, "height": 30, "operation": "new", "body_name": "Mark"}));
        let drawing = run(&mut s, "drawing.create", json!({}));
        let sheet = drawing["sheets"][0]["id"].clone();
        let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1"}))["view"].clone();
        // The other piece has a face there too, so the one of `Block` is given by its index.
        let wall = listed(&mut s, "Block").iter().position(|(_, _, c)| (c[0] - 60.0).abs() < 1e-6);
        let kind = json!({"faces": {"a": [-10, 20, 15], "b": {"body": "Block", "index": wall}}});
        let added = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": kind}));
        assert!(added["value"].as_f64().is_some_and(|mm| (mm - 70.0).abs() < 1e-6), "{added}");
        run(&mut s, "drawing.close", json!({}));
        if opened {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("dimension.sc");
            run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
            s = crate::session();
            run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
        }
        run(&mut s, "timeline.rollback", json!({"feature": "Split"}));
        run(&mut s, "timeline.delete", json!({"feature": "Split"}));
        // It reads what it did: nothing to say.
        assert_eq!(run(&mut s, "solid.split_body", split_at_60())["warning"], Value::Null, "older: {older}, opened: {opened}");
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        assert_eq!(names_where_placed(&s), !older, "older: {older}, opened: {opened}");
        run(&mut s, "drawing.open", json!({"drawing": drawing["id"]}));
        let read = run(&mut s, "drawing.dimension.inspect", json!({"dimension": added["dimension"]}));
        assert!(read["value"].as_f64().is_some_and(|mm| (mm - 70.0).abs() < 1e-6), "older: {older}, opened: {opened}: {read}");
    }
}

/// A joint origin picked with the new names and a dimension from before, on one face: the place of the first
/// decides, the dimension then reads to the wall at 90, and the split made again says to check its drawing.
#[test]
fn a_split_made_again_says_when_a_drawing_dimension_reads_something_else() {
    let mut s = cut_from_another_component(30, 30, 75);
    run(&mut s, "joint.origin", json!({"name": "Mount", "occurrence": 0, "face": [60, 20, 15]}));
    let split = id(&s, "Split");
    s.doc_mut().feature_mut(split).unwrap().tool_faces_where_placed = false;
    s.refresh();
    run(&mut s, "solid.box", json!({"corner": [-20, 0, 0], "length": 10, "width": 40, "height": 30, "operation": "new", "body_name": "Mark"}));
    let drawing = run(&mut s, "drawing.create", json!({}));
    let sheet = drawing["sheets"][0]["id"].clone();
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1"}))["view"].clone();
    let wall = listed(&mut s, "Block").iter().position(|(_, _, c)| (c[0] - 60.0).abs() < 1e-6);
    let kind = json!({"faces": {"a": [-10, 20, 15], "b": {"body": "Block", "index": wall}}});
    let added = run(&mut s, "drawing.dimension.add", json!({"view": view, "kind": kind}));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": "Split"}));
    let reply = run(&mut s, "solid.split_body", split_at_60());
    assert!(names_where_placed(&s));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert_eq!(
        solidcraft_engine::cmd::places_to_check(warning),
        Some(format!("drawing `{}`", drawing["name"].as_str().unwrap()).as_str()),
        "{reply}"
    );
    run(&mut s, "drawing.open", json!({"drawing": drawing["id"]}));
    let read = run(&mut s, "drawing.dimension.inspect", json!({"dimension": added["dimension"]}));
    assert!(read["value"].as_f64().is_some_and(|mm| (mm - 100.0).abs() < 1e-6), "{read}");
}

/// A live preview leaves the new split as it is, without building the later steps, and OK, which is offered what
/// the preview built, still looks: the step of the older design stays on its face.
#[test]
fn a_split_made_again_after_its_preview_keeps_the_later_step_on_its_face() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/moved-cutter-faces-0.79.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    run(&mut s, "timeline.rollback", json!({"feature": "Split"}));
    run(&mut s, "timeline.delete", json!({"feature": "Split"}));
    let params = split_at_60();
    let (preview, evaluated) = s.preview_world_evaluated(&[("solid.split_body".to_string(), params.clone())]).unwrap();
    assert!(preview.doc.features.iter().find(|f| f.name == "Split").unwrap().tool_faces_where_placed);
    s.prime_also(&evaluated);
    run(&mut s, "solid.split_body", params);
    assert!(!names_where_placed(&s));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!(walls_at(&mut s), [62.0, 90.0]);
}

/// A note saves the name of an edge and no place on it, so nothing says which of two walls it means: the split
/// made again under it says so, naming its drawing. Not for a note on another edge, nor where the cutting
/// body's component was not moved, where both ways of naming agree.
#[test]
fn a_split_made_again_under_a_note_on_its_face_says_to_check_it() {
    for (moved, on_cut, pasted, asks) in [(30, true, false, true), (30, true, true, true), (30, false, false, false), (0, true, false, false)] {
        let case = format!("moved {moved}, on the cut {on_cut}, pasted {pasted}");
        let mut s = cut_from_another_component(60 - moved, moved, 75);
        let drawing = run(&mut s, "drawing.create", json!({}));
        let sheet = drawing["sheets"][0]["id"].clone();
        let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1"}))["view"].clone();
        let edges = run(&mut s, "model.edges", json!({"body": "Block"}))["edges"].clone();
        let (x, y) = if on_cut { (60.0, 20.0) } else { (75.0, 0.0) };
        let at = |e: &Value, k: usize, x: f64| e["mid"][k].as_f64().is_some_and(|m| (m - x).abs() < 1e-6);
        let index = edges.as_array().unwrap().iter().find(|e| at(e, 0, x) && at(e, 1, y) && at(e, 2, 30.0)).unwrap()["index"].clone();
        let anchor = json!({"edge": {"view": view, "edge": {"body": "Block", "index": index}}});
        run(&mut s, "drawing.note.add", json!({"anchor": anchor, "at": [60, 40], "content": "Deburr"}));
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "timeline.copy", json!({"features": ["Split"]}));
        run(&mut s, "timeline.delete", json!({"feature": "Split"}));
        let reply = if pasted {
            run(&mut s, "timeline.paste", json!({}))["notices"].to_string()
        } else {
            let params = split_at_60();
            run(&mut s, "solid.split_body", params)["warning"].to_string()
        };
        let places = solidcraft_engine::cmd::places_to_check(&reply);
        assert_eq!(places.is_some(), asks, "{case}: {reply}");
        let name = drawing["name"].as_str().unwrap();
        assert!(places.is_none_or(|places| places.starts_with(&format!("drawing `{name}`"))), "{case}: {reply}");
    }
}

/// The same for a round, which holds the names of edges, and for a split that is pasted in front of the step.
#[test]
fn a_split_made_again_or_pasted_keeps_a_round_picked_with_the_older_names() {
    for pasted in [false, true] {
        let mut s = cut_from_another_component(30, 30, 75);
        run(&mut s, "timeline.copy", json!({"features": ["Split"]}));
        // As an older build made it.
        let split = id(&s, "Split");
        s.doc_mut().feature_mut(split).unwrap().tool_faces_where_placed = false;
        s.refresh();
        run(&mut s, "solid.fillet", json!({"edges": [[60, 20, 30]], "body": "Block", "radius": 2, "name": "Round"}));
        let round = s.doc.features.iter().find(|f| f.name == "Round").unwrap();
        assert!(round.edge_names[0].contains(":side:l3"), "{round:?}");
        if pasted {
            run(&mut s, "timeline.rollback", json!({"feature": "Split"}));
            run(&mut s, "timeline.delete", json!({"feature": "Split"}));
            run(&mut s, "timeline.paste", json!({}));
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
        } else {
            split_again(&mut s, |_| {});
        }
        let split = s.doc.features.iter().find(|f| f.name.starts_with("Split")).unwrap();
        assert!(!split.tool_faces_where_placed, "pasted {pasted}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "pasted {pasted}: {:?}", s.model.results);
        let faces = listed(&mut s, "Block");
        let height = |x: f64| faces.iter().filter(|(_, _, c)| (c[0] - x).abs() < 1e-6).map(|(_, _, c)| c[2]).collect::<Vec<_>>();
        let (rounded, whole) = (height(60.0), height(90.0));
        assert!(rounded.len() == 1 && (rounded[0] - 14.0).abs() < 1e-6, "pasted {pasted}: {faces:?}");
        assert!(whole.len() == 1 && (whole[0] - 15.0).abs() < 1e-6, "pasted {pasted}: {faces:?}");
    }
}

/// `surface-cut-faces-0.79.0.sc`, saved by SolidCraft 0.79.0: a 100 x 40 x 30 block split at x = 60 by the
/// surface body `Sheet`, with `Twin` in the same place. `Push` moves the cut face of the piece `Block` in by
/// 2, and `Round` is a 2 mm round on the top edge of the other piece's. 0.79.0 named both faces after the
/// body it met first, `Twin`; they still answer to that name, so both steps stay there through an edit.
#[test]
fn steps_saved_by_0_79_0_on_faces_a_surface_body_cut_keep_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-cut-faces-0.79.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let twins = format!("F{}:side:l1", id(&s, "Twin"));
    assert_eq!(s.doc.features.iter().find(|f| f.name == "Push").unwrap().face_names, [twins.as_str()]);
    // The round takes (1 - π/4) 2² off each mm of its edge.
    let round = |edge: f64| (4.0 - std::f64::consts::PI) * edge;
    let check = |s: &Session, push: f64, rest: f64, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        assert!(has_volume(s, "Block", push) && has_volume(s, "Block (1)", rest), "{when}: {}, {}", volume_of(s, "Block"), volume_of(s, "Block (1)"));
    };
    check(&s, 69_600.0, 48_000.0 - round(40.0), "as saved");
    run(&mut s, "timeline.compute_all", json!({}));
    check(&s, 69_600.0, 48_000.0 - round(40.0), "built again");
    run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 25], "length": 60, "width": 5, "height": 10, "operation": "cut", "name": "Notch"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    // The notch takes 38 x 5 x 5 and 20 x 5 x 5, and 5 mm of the rounded edge.
    check(&s, 69_600.0 - 950.0, 48_000.0 - 500.0 - round(35.0), "with a notch");
}

/// A surface body that zigzags across the block cuts four faces into one piece. A step on the first stays
/// on it, and does not move to another of them, when a round or a chamfer before the split gives the faces
/// other numbers: the result is the one of a design built with that change from the start.
#[test]
fn a_step_on_one_of_four_faces_a_zigzag_surface_cut_does_not_move_to_another() {
    let edits = [
        ("solid.fillet", json!({"edges": [[50, 0, 30]], "radius": 3})),
        ("solid.chamfer", json!({"edges": [[50, 0, 30], [50, 40, 30]], "distance": 2})),
    ];
    let build = |edit: Option<&(&str, Value)>| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 30, "body_name": "Block", "name": "Base"}));
        if let Some((command, params)) = edit {
            run(&mut s, command, params.clone());
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Zigzag"}));
        let points = [[55, -10], [65, 10], [55, 20], [65, 30], [55, 50]];
        run(&mut s, "sketch.line", json!({"points": points, "ids": ["l1", "l2", "l3", "l4"]}));
        run(&mut s, "sketch.finish", json!({}));
        let curves = ["l1", "l2", "l3", "l4"];
        run(
            &mut s,
            "surface.extrude",
            json!({"sketch": "Zigzag", "curves": curves, "distance": 120, "direction": "symmetric", "body_name": "Sheet", "name": "Sheet"}),
        );
        let tool = json!({"body": "Sheet", "point": [60, 0, 1]});
        run(&mut s, "solid.split_body", json!({"body": "Block", "tool": tool, "tool_sheet": "body", "keep_name_at": [45, 20, 15], "name": "Split"}));
        // Halfway along y 0 to 10 of the first line, where the block holds it.
        run(&mut s, "solid.offset_face", json!({"faces": [[62.5, 5, 15]], "body": "Block", "distance": -1, "name": "Push"}));
        s
    };
    let plain = build(None);
    let sheet = id(&plain, "Sheet");
    let mut cut: Vec<String> = names(&plain, "Block").into_iter().map(|(name, _)| name).filter(|name| name.contains(":side:")).collect();
    cut.sort();
    assert_eq!(cut, ["l1", "l2", "l3", "l4"].map(|line| format!("F{sheet}:side:{line}")));
    for edit in &edits {
        let mut s = build(None);
        run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
        run(&mut s, edit.0, edit.1.clone());
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        assert_eq!((error(&s, "Push"), warning(&s, "Push")), (None, None), "{edit:?}");
        let want = volume_of(&build(Some(edit)), "Block");
        assert!(has_volume(&s, "Block", want), "{edit:?}: {}, want {want}", volume_of(&s, "Block"));
    }
}

/// A Solid Sweep names the faces that lie on the body it carries after that body's: an 8 mm cube carried a
/// quarter turn about z. An Offset Face on the one at y = 0 stays there when the cube gets a notch before
/// the sweep, as in a design built with the notch from the start.
#[test]
fn a_solid_sweep_names_its_end_after_the_body_it_carries_and_keeps_its_steps() {
    let notch = json!({"corner": [19, -1, 6], "length": 4, "width": 10, "height": 5, "operation": "cut", "name": "Notch"});
    let build = |notched: bool| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 8, "width": 8, "height": 8, "body_name": "Cube", "name": "Cube"}));
        if notched {
            run(&mut s, "solid.box", notch.clone());
        }
        let turn = json!({"tool": "Cube", "motion": "turn", "angle": "90 deg", "axis": [0, 0, 1], "origin": [0, 0, 0], "body_name": "Swept"});
        run(&mut s, "solid.solid_sweep", turn);
        run(&mut s, "solid.offset_face", json!({"faces": [[25, 0, 3]], "body": "Swept", "distance": -1, "name": "Push"}));
        s
    };
    let mut s = build(false);
    let cube = id(&s, "Cube");
    assert_eq!(s.doc.features.iter().find(|f| f.name == "Push").unwrap().face_names, [format!("F{cube}:-y")]);
    run(&mut s, "timeline.rollback", json!({"feature": "Cube"}));
    run(&mut s, "solid.box", notch.clone());
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!((error(&s, "Push"), warning(&s, "Push")), (None, None));
    let want = volume_of(&build(true), "Swept");
    assert!(has_volume(&s, "Swept", want), "{}, want {want}", volume_of(&s, "Swept"));
}

/// A Tab Slot names the end of each tab after the face of the slot plate it is level with. An Offset Face
/// of 2 mm on the first of three tabs stays on a tab's end when there are four: each is 18 mm wide (three
/// times the wall's 6 mm), so the wall gains 18 x 6 x 2 = 216 mm³ over one without that step.
#[test]
fn a_tab_slot_names_a_tabs_end_after_the_plate_it_goes_through_and_keeps_its_steps() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 6, "body_name": "Bottom", "name": "Bottom"}));
    let wall = json!({"corner": [20, 30, 6], "length": 120, "width": 6, "height": 60, "operation": "new", "body_name": "Wall", "name": "Wall"});
    run(&mut s, "solid.box", wall);
    run(&mut s, "solid.tab_slot", json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "count": 3, "name": "Joints"}));
    let bottom = id(&s, "Bottom");
    let faces = run(&mut s, "model.faces", json!({"body": "Wall"}));
    let mut ends: Vec<(f64, String)> = faces["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["centroid"][2].as_f64().unwrap().abs() < 1e-9)
        .map(|f| (f["centroid"][0].as_f64().unwrap(), f["name"].as_str().unwrap().to_string()))
        .collect();
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(ends.iter().map(|(_, name)| name.clone()).collect::<Vec<_>>(), [1, 2, 3].map(|k| format!("F{bottom}:-z#{k}")));

    run(&mut s, "solid.offset_face", json!({"faces": [[ends[0].0, 33, 0]], "body": "Wall", "distance": 2, "name": "Push"}));
    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"count": "4"}}));
    assert_eq!(error(&s, "Push"), None);
    let pushed = volume_of(&s, "Wall");
    run(&mut s, "timeline.suppress", json!({"feature": "Push", "suppressed": true}));
    let want = volume_of(&s, "Wall") + 216.0;
    assert!((pushed - want).abs() < 1e-3, "{pushed}, want {want}");
}

/// The same where several surface bodies cut in one split: each face is named after the one that cut it,
/// and a step on each stays there.
#[test]
fn faces_two_surface_bodies_cut_in_one_split_are_named_after_their_own() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 30, "body_name": "Block", "name": "Base"}));
    standing_sheet(&mut s, "Sheet", 60.0);
    standing_sheet(&mut s, "Other", 30.0);
    let tool = json!({"body": "Sheet", "point": [60, 20, 1]});
    run(&mut s, "solid.split_body", json!({"body": "Block", "tool": tool, "tool_sheet": "body", "tool_bodies": ["Other"], "name": "Split"}));
    // The piece between the two, 30 x 40 x 30, has a face of each.
    let pieces: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|name| name.starts_with("Block")).collect();
    let middle: Vec<String> =
        pieces.into_iter().filter(|name| listed(&mut s, name).iter().filter(|(_, _, c)| c[0] == 30.0 || c[0] == 60.0).count() == 2).collect();
    let [middle] = middle.as_slice() else { panic!("{middle:?}") };
    for (x, by) in [(30.0, "Other"), (60.0, "Sheet")] {
        let named: Vec<String> = listed(&mut s, middle).into_iter().filter(|(_, _, c)| (c[0] - x).abs() < 1e-6).map(|(name, ..)| name).collect();
        assert_eq!(named, [format!("F{}:side:l1", id(&s, by))], "at x = {x}");
    }
    run(&mut s, "solid.offset_face", json!({"faces": [[60, 20, 15]], "body": middle, "distance": -2, "name": "Push 60"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[30, 20, 15]], "body": middle, "distance": -3, "name": "Push 30"}));
    run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [20, 0, 25], "length": 60, "width": 5, "height": 10, "operation": "cut", "name": "Notch"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert_eq!((error(&s, "Push 60"), error(&s, "Push 30")), (None, None));
    // 33 to 58, by 40 x 30 less the notch's 5 x 5.
    assert!(has_volume(&s, middle, 25.0 * 1175.0), "{}", volume_of(&s, middle));
    let bounds = s.model.state().body(middle).unwrap().mesh().bounds();
    assert!((bounds.min.x - 33.0).abs() < 1e-6 && (bounds.max.x - 58.0).abs() < 1e-6, "{bounds:?}");
}

/// A disc whose top a round groove along x splits into two pieces of one name, numbered by
/// place: `F1:top#1` on the -y side, `F1:top#2` on the +y side.
fn grooved_disc() -> Value {
    json!([
        {"command": "solid.cylinder", "params": {"radius": 20, "height": 10, "body_name": "Disc"}},
        {"command": "solid.cylinder", "params": {"axis": [1, 0, 0], "base": [-25, 0, 10], "radius": 3, "height": 60, "operation": "cut"}}
    ])
}

/// #3902: a torus with a closed, twisted square sweep cut inside it split the sweep's walls into
/// pieces truck returned in a different order on each evaluation (SMLib keeps those walls
/// whole), and a grooved disc's top is two pieces of one name. Pieces are numbered by where they
/// lie, so every fresh evaluation gives each face the same name.
#[test]
fn split_pieces_keep_their_numbers_across_evaluations() {
    let torus: Value = serde_json::from_str(include_str!("../../../../examples/regressions/closed_sweep_torus_cut.json")).unwrap();
    for (script, pieces) in [(torus, false), (grooved_disc(), true)] {
        let mut s = crate::session();
        s.run_script(&script).unwrap();
        let body = s.model.state().bodies.first().map(|b| b.name.clone()).expect("a body");
        let named = |s: &mut Session| -> Vec<(String, [i64; 3])> {
            let mut faces: Vec<(String, [i64; 3])> = listed(s, &body).into_iter().map(|(n, _, c)| (n, c.map(|x| x.round() as i64))).collect();
            faces.sort();
            faces
        };
        let first = named(&mut s);
        assert_eq!(first.iter().any(|(n, _)| n.contains('#')), pieces, "split pieces: {first:?}");
        for run in 0..10 {
            let mut fresh = crate::session_new(solidcraft_doc::Document::clone(&s.doc));
            fresh.refresh();
            assert_eq!(named(&mut fresh), first, "evaluation {run}");
        }
    }
}

/// #32314: two sizes changed in one `parameters.change` left a slot arc's end within the sketch
/// solver's tolerance of its circle (1e-9 mm), 1.2e-10 rad from where the profile's segment ends.
/// The cut's walls on that arc were then not matched to it, got names from geometry, and the next
/// sketch on the flange's face was refused: "this face's history is not exact".
#[test]
fn hole_walls_keep_their_curves_names_when_two_sizes_change_at_once() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/face_sketch_after_two_sizes_change.json")).unwrap();
    let mut s = crate::session();
    s.run_script(&script).unwrap();
    let failed: Vec<(String, String)> = s.doc.features.iter().filter_map(|f| Some((f.name.clone(), s.model.result(f.id)?.error.clone()?))).collect();
    assert!(failed.is_empty(), "{failed:?}");
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).expect("a body");
    let names: Vec<String> = listed(&mut s, &body).into_iter().map(|(name, ..)| name).collect();
    for wall in ["F5:side:a2#1", "F5:side:a2#2", "F7:side:c1#1", "F7:side:c2#2"] {
        assert!(names.iter().any(|n| n == wall), "{wall} in {names:?}");
    }
}

/// A design saved before #32314's fix can hold a reference to a hole wall under the name the wall
/// had while its arc was not matched to its sketch curve: a name from geometry, here the slot
/// wall's edge as `F3:bottom…|F3:top…#[F3:bottom…]#1`. The wall is named after its curve now
/// (`F5:side:a2#1`), as it was on the next rebuild that solved the arc closely before the fix
/// too. The geometric name says nothing of the curve, so the reference is not guessed at: the
/// chamfer asks for its edge again, naming the reference, and nothing else in the design fails
/// or moves. Picked again, it builds on the wall as a chamfer made today does.
#[test]
fn a_hole_wall_reference_saved_under_its_geometric_name_asks_for_the_edge_again() {
    let script: Value = serde_json::from_str(include_str!("../../../../examples/regressions/face_sketch_after_two_sizes_change.json")).unwrap();
    // The part with its slot cut and both sizes changed at once, without the mid holes.
    let steps = script["commands"].as_array().unwrap();
    let mut s = crate::session();
    let commands: Vec<Value> = [&steps[..48], &steps[65..]].concat();
    s.run_script(&json!({"commands": commands})).unwrap();
    let pick = json!([-524.3354297693334, -1384.4868972701925, -12.491060009458746]);
    run(&mut s, "solid.chamfer", json!({"edges": [pick], "distance": 0.3, "name": "WallChamfer"}));
    let chamfer = id(&s, "WallChamfer");
    let exact = vec!["F3:bottom:F2:side:l2|F5:side:a2#1".to_string()];
    assert_eq!(s.doc.feature(chamfer).unwrap().edge_names, exact);
    assert_eq!(error(&s, "WallChamfer"), None);
    let built = volume_of(&s, "Body1");

    // The name main stored for this edge after the same one-step change.
    let stored = "F3:bottom:F2:side:l2|F3:top:F2:side:l2#[F3:bottom:F2:side:l2]#1".to_string();
    s.doc_mut().feature_mut(chamfer).unwrap().edge_names = vec![stored.clone()];
    s.refresh();
    assert_eq!(reselect(&s, "WallChamfer"), Some(stored), "{:?}", error(&s, "WallChamfer"));
    let failed: Vec<String> =
        s.doc.features.iter().filter(|f| s.model.result(f.id).is_some_and(|r| r.error.is_some())).map(|f| f.name.clone()).collect();
    assert_eq!(failed, ["WallChamfer"], "only the chamfer asks");
    // No chamfer was built on another edge: the part is the one without it.
    let without = volume_of(&s, "Body1");
    assert!(without > built + 1e-3, "{without} vs {built}");

    // Picked again it is the chamfer on the wall.
    s.doc_mut().feature_mut(chamfer).unwrap().edge_names = exact;
    s.refresh();
    assert_eq!(error(&s, "WallChamfer"), None);
    let again = volume_of(&s, "Body1");
    assert!((again - built).abs() < 1e-9, "{again} vs {built}");
}

/// #3902: a design saved before the pieces of a face were numbered by place opens with its
/// features marked `kernel_piece_order`, and evaluates: its pieces are named alike every time it
/// is evaluated. (Which numbers they get is not promised to be the ones it was saved with.)
#[test]
fn a_design_saved_before_pieces_were_numbered_by_place_opens_marked_and_names_alike() {
    let mut s = crate::session();
    s.run_script(&grooved_disc()).unwrap();
    let by_place = listed(&mut s, "Disc");
    // As a build before the change saved it: its features carry no mark, and the file does not
    // list the change among those it has.
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for f in file["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("kernel_piece_order");
    }
    if let Some(Value::Array(pending)) = file.get_mut("format_pending") {
        pending.retain(|c| c != "face-pieces-by-place");
    }
    // 0.18.3 folded the change into format 29, so a build before it wrote 28.
    file["format"] = Value::String(solidcraft_doc::format::format_string(28));
    let old = solidcraft_doc::Document::from_json(&file.to_string()).unwrap();
    assert!(old.features.iter().all(|f| f.kernel_piece_order), "the features of an older design keep the old numbering");
    let mut reopened = crate::session_new(old);
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    let kept = listed(&mut reopened, "Disc");
    assert_eq!(kept.len(), by_place.len());
    let mut legacy = solidcraft_doc::Document::clone(&s.doc);
    legacy.features.iter_mut().for_each(|f| (f.kernel_piece_order, f.least_face_piece_order) = (true, true));
    let mut saved_with = crate::session_new(legacy);
    saved_with.refresh();
    assert_eq!(listed(&mut saved_with, "Disc"), kept);
}

/// #34710: `fillet-tube-rim-pieces-0.69.0.sc` is `fillet-tube-rim-auto-0.56.0.sc` (a 100 x 100 x 50
/// square tube, walls 10, its rims rounded 5) with two copied faces the 0.69.0 release CLI added:
/// `T` and `U`, each `surface.offset` at distance 0 of one of the top round's four turns at the
/// tube's inside corners. The four are told apart only by the number along their spread, which is
/// as long in x as in y, so the last bits of their centres choose the axis, and saved `#2` and `#3`
/// mean the numbers the mesh's centres give. The turn at the corner (90, 10) sweeps the round about
/// that corner, so it fills x 90 to 95, y 5 to 10, z 45 to 50, and the one at (10, 90) mirrors it.
/// With the tube's sides taken from 100 to 40 mm those corners are (30, 10) and (10, 30).
#[test]
fn pieces_numbered_by_0_69_0_are_the_faces_they_were_picked_on() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-tube-rim-pieces-0.69.0.sc");
    let at_corners = |s: &mut Session, far: f64, when: &str| {
        for (body, x, y) in [("T", far, 5.0), ("U", 5.0, far)] {
            let m = run(s, "inspect.measure", json!({"bodies": [body]}));
            assert_eq!(m["bodies"][0]["faces"], 1, "{when}: {m}");
            let bbox = &m["bodies"][0]["bbox"];
            for (i, low) in [x, y, 45.0].into_iter().enumerate() {
                let (min, max) = (bbox["min"][i].as_f64().unwrap(), bbox["max"][i].as_f64().unwrap());
                assert!((min - low).abs() < 1e-6 && (max - low - 5.0).abs() < 1e-6, "{when}: {body} is on another corner: {bbox}");
            }
        }
    };
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    for (feature, number) in [("OffsetSurface1", 2), ("OffsetSurface2", 3)] {
        let saved = &opened.doc.features.iter().find(|f| f.name == feature).unwrap().face_names;
        assert_eq!(*saved, [format!("F8:blend(F6:side:l4|F6:top)#[F6:top]#{number}")]);
    }
    at_corners(&mut opened, 90.0, "opened");
    let _ = opened.settle_recheck(true);
    at_corners(&mut opened, 90.0, "rebuilt beside the window");
    change(&mut opened, "d2", "40 mm");
    change(&mut opened, "d3", "40 mm");
    at_corners(&mut opened, 30.0, "with 40 mm sides");
}

/// The design of [`pieces_numbered_by_0_69_0_are_the_faces_they_were_picked_on`], opened.
fn tube_with_corner_pieces() -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-tube-rim-pieces-0.69.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    s
}

/// `T` lies on the round at the tube's inside corner (`d3` - 10, 10) and `U` on the one at (10, `d2` - 10), in the
/// tube's sketch, for a tube `size` = [`d3`, `d2`, `d5`]. The round turns about its corner with radius 5, so its
/// piece fills 5 mm outward from the corner along both sides and 5 mm down from the top. `axes` are the world axes
/// (0 x, 1 y, 2 z) the sketch's x and y and the tube's height run along.
fn assert_pieces_at_their_corners(s: &mut Session, size: [f64; 3], axes: [usize; 3], when: &str) {
    let [d3, d2, d5] = size;
    for (body, low) in [("T", [d3 - 10.0, 5.0, d5 - 5.0]), ("U", [5.0, d2 - 10.0, d5 - 5.0])] {
        let m = run(s, "inspect.measure", json!({"bodies": [body]}));
        assert_eq!(m["bodies"][0]["faces"], 1, "{when}: {m}");
        let bbox = &m["bodies"][0]["bbox"];
        for (axis, low) in axes.into_iter().zip(low) {
            let (min, max) = (bbox["min"][axis].as_f64().unwrap(), bbox["max"][axis].as_f64().unwrap());
            assert!((min - low).abs() < 1e-6 && (max - low - 5.0).abs() < 1e-6, "{when}: {body} is on another corner: {bbox}");
        }
    }
}

/// #38805: the four turns of the tube's top round are told apart only by a number along their spread. Changing the
/// tube's height, or making its shorter side the longer one, turned the axis they were numbered along, and the
/// copied faces `T` and `U` traded corners.
#[test]
fn numbered_pieces_keep_their_numbers_when_a_dimension_changes() {
    let upright = [0, 1, 2];
    for (name, value, size) in [
        ("d5", 60.0, [100.0, 100.0, 60.0]),
        ("d5", 40.0, [100.0, 100.0, 40.0]),
        ("d3", 120.0, [120.0, 100.0, 50.0]),
        ("d3", 80.0, [80.0, 100.0, 50.0]),
        ("d2", 120.0, [100.0, 120.0, 50.0]),
        ("d2", 80.0, [100.0, 80.0, 50.0]),
    ] {
        let mut s = tube_with_corner_pieces();
        assert_pieces_at_their_corners(&mut s, [100.0, 100.0, 50.0], upright, "opened");
        let when = format!("{name} = {value} mm");
        change(&mut s, name, &format!("{value} mm"));
        assert_pieces_at_their_corners(&mut s, size, upright, &when);
        change(&mut s, name, if name == "d5" { "50 mm" } else { "100 mm" });
        assert_pieces_at_their_corners(&mut s, [100.0, 100.0, 50.0], upright, &format!("back from {when}"));
    }
}

/// The numbered pieces whose direction is kept: the feature that keeps it, and the pieces.
fn kept_counts(s: &Session) -> Vec<(u64, String)> {
    s.doc.features.iter().flat_map(|f| f.piece_axes.iter().map(|a| (f.id, a.pieces.clone()))).collect()
}

/// #38805: the direction the pieces are counted along turns with the body. The tube's sketch goes from XY onto YZ
/// (its x along y, its y along z, its height along x), is resized there, and comes back.
#[test]
fn numbered_pieces_keep_their_numbers_when_the_body_turns_and_changes_size() {
    let (upright, turned) = ([0, 1, 2], [1, 2, 0]);
    let mut s = tube_with_corner_pieces();
    let sketch = s.doc.features.iter().find(|f| f.id == 5).map(|f| f.name.clone()).unwrap();
    run(&mut s, "sketch.redefine", json!({"sketch": sketch.clone(), "plane": "YZ"}));
    assert_pieces_at_their_corners(&mut s, [100.0, 100.0, 50.0], turned, "on YZ");
    change(&mut s, "d3", "120 mm");
    assert_pieces_at_their_corners(&mut s, [120.0, 100.0, 50.0], turned, "on YZ, d3 = 120 mm");
    change(&mut s, "d2", "150 mm");
    assert_pieces_at_their_corners(&mut s, [120.0, 150.0, 50.0], turned, "on YZ, d2 = 150 mm");
    change(&mut s, "d5", "300 mm");
    assert_pieces_at_their_corners(&mut s, [120.0, 150.0, 300.0], turned, "on YZ, d5 = 300 mm");
    run(&mut s, "sketch.redefine", json!({"sketch": sketch, "plane": "XY"}));
    assert_pieces_at_their_corners(&mut s, [120.0, 150.0, 300.0], upright, "back on XY");
}

/// #38805: the direction is read as the design opens, which is no change of it, is saved with it, and undo and redo
/// keep it.
#[test]
fn the_way_numbered_pieces_are_counted_is_saved_and_survives_undo() {
    let upright = [0, 1, 2];
    let count = vec![(8, "F8:blend(F6:side:l4|F6:top)#[F6:top]".to_string())];
    let mut s = tube_with_corner_pieces();
    assert_eq!(kept_counts(&s), count);
    assert!(!s.is_dirty(), "opening is no change");

    change(&mut s, "d3", "120 mm");
    run(&mut s, "edit.undo", json!({}));
    assert_pieces_at_their_corners(&mut s, [100.0, 100.0, 50.0], upright, "undone");
    assert_eq!(kept_counts(&s), count);
    run(&mut s, "edit.redo", json!({}));
    assert_pieces_at_their_corners(&mut s, [120.0, 100.0, 50.0], upright, "redone");

    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(kept_counts(&reopened), count);
    assert_pieces_at_their_corners(&mut reopened, [120.0, 100.0, 50.0], upright, "opened again");
    change(&mut reopened, "d2", "150 mm");
    assert_pieces_at_their_corners(&mut reopened, [120.0, 150.0, 50.0], upright, "opened again, d2 = 150 mm");
}

/// #38805: a design of an earlier build saved with its timeline marker before the round gets its direction as it
/// opens: a dimension changed there, before the round is built again, moves no copied face.
#[test]
fn a_design_saved_rolled_back_keeps_its_numbered_pieces_at_their_corners() {
    let s = tube_with_corner_pieces();
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let round = s.doc.features.iter().position(|f| f.id == 8).unwrap();
    saved["marker"] = json!(round);
    for f in saved["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("piece_axes");
    }
    let doc = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap();
    assert!(doc.marker == Some(round) && doc.features.iter().all(|f| f.piece_axes.is_empty()));
    let mut s = Session::opened_at(doc, None, None);
    assert_eq!(kept_counts(&s), kept_counts(&tube_with_corner_pieces()));
    change(&mut s, "d3", "120 mm");
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    assert_pieces_at_their_corners(&mut s, [120.0, 100.0, 50.0], [0, 1, 2], "rolled to the end");
}

/// #38805: a pasted copy counts its pieces as its original does, also where that is no longer their longest spread.
#[test]
fn a_pasted_copy_counts_its_numbered_pieces_as_the_original() {
    let mut s = tube_with_corner_pieces();
    change(&mut s, "d3", "120 mm");
    let copied: Vec<String> = s.doc.features.iter().filter(|f| (5..=8).contains(&f.id)).map(|f| f.name.clone()).collect();
    run(&mut s, "timeline.copy", json!({"features": copied}));
    let pasted = run(&mut s, "timeline.paste", json!({"translate": [300, 0, 0]}));
    assert_eq!(pasted["errors"], json!([]));
    let id = |i: usize| pasted["pasted"][i]["id"].as_u64().unwrap();
    let last = pasted["pasted"].as_array().unwrap().len() - 1;
    let kept = |id: u64| -> solidcraft_doc::PieceAxis {
        let [kept] = s.doc.feature(id).unwrap().piece_axes.as_slice() else { panic!("feature {id}") };
        kept.clone()
    };
    let (original, copy) = (kept(8), kept(id(last)));
    assert_eq!(copy.along, original.along);
    assert_ne!(copy.pieces, original.pieces);
    // Each of the copy's corner pieces lies 300 mm along x from the original's of the same number.
    let bodies: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    let faces: Vec<_> = bodies.iter().flat_map(|body| listed(&mut s, body)).collect();
    let at = |name: String| faces.iter().find(|(n, _, _)| *n == name).unwrap_or_else(|| panic!("no {name} in {faces:?}")).2;
    for k in 1..=4 {
        let (from, to) = (at(format!("{}#{k}", original.pieces)), at(format!("{}#{k}", copy.pieces)));
        for (axis, by) in [300.0, 0.0, 0.0].into_iter().enumerate() {
            assert!((to[axis] - from[axis] - by).abs() < 1e-6, "#{k}: {from:?} {to:?}");
        }
    }
}

/// #38805: a face picked in this session keeps its corner too, and only pieces a feature refers to are kept: the
/// tube without the two copied faces keeps none.
#[test]
fn a_numbered_piece_picked_now_keeps_its_corner_when_a_dimension_changes() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-tube-rim-auto-0.56.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(kept_counts(&s), []);
    // A point of the round turning about (90, 10): 45 degrees round the corner and 45 degrees over the round.
    let (r, half) = (5.0, std::f64::consts::FRAC_1_SQRT_2);
    let (out, up) = (r * (1.0 - half) * half, 45.0 + r * half);
    let picks = [("T", [90.0 + out, 10.0 - out, up]), ("U", [10.0 - out, 90.0 + out, up])];
    let pick = |s: &mut Session| {
        for (body, at) in picks {
            run(s, "surface.offset", json!({"faces": [at], "distance": 0, "body_name": body}));
        }
    };
    pick(&mut s);
    assert_eq!(kept_counts(&s).len(), 1);
    // Taken back and picked again, the direction is kept again.
    for _ in picks {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(kept_counts(&s), []);
    pick(&mut s);
    assert_eq!(kept_counts(&s).len(), 1);
    for (name, value, size) in [("d3", 120.0, [120.0, 100.0, 50.0]), ("d2", 150.0, [120.0, 150.0, 50.0]), ("d5", 40.0, [120.0, 150.0, 40.0])] {
        change(&mut s, name, &format!("{value} mm"));
        assert_pieces_at_their_corners(&mut s, size, [0, 1, 2], &format!("{name} = {value} mm"));
    }
}

/// The lid of `script` (#22230): its centre of mass's z, and the z of the centres of its four
/// round cylinders (the rounds along the outline's lines) as `model.faces` gives them, the command
/// the issue measured with, after checking it is one shell of 8 sides, 2 caps and 8 rounds (18
/// faces, 40 edges, 24 vertices) of the reporter's volume.
fn lid_rounds(script: &Value, edits: &[(&str, &str)]) -> (f64, Vec<f64>) {
    let mut s = crate::session();
    s.run_script(script).unwrap();
    for (name, expression) in edits {
        change(&mut s, name, expression);
    }
    assert_eq!(error(&s, "LidTopRound"), None);
    let m = solidcraft_kernel::measure(&s.model.state().body("Lid").expect("Lid").body).unwrap();
    assert_eq!((m.faces, m.edges, m.vertices, m.shells), (18, 40, 24, 1));
    assert!((m.volume - 23497.934).abs() < 1e-2, "volume {}", m.volume);
    let faces = run(&mut s, "model.faces", json!({"body": "Lid"}))["faces"].as_array().cloned().unwrap_or_default();
    let round = |f: &&Value| f["name"].as_str().is_some_and(|n| n.starts_with("F45:"));
    assert_eq!(faces.iter().filter(round).count(), 8, "{faces:?}");
    let cylinders: Vec<f64> = faces.iter().filter(round).filter(|f| !f["cylinder"].is_null()).filter_map(|f| f["centroid"][2].as_f64()).collect();
    assert_eq!(cylinders.len(), 4, "{faces:?}");
    (m.centroid.z, cylinders)
}

/// The fillet of the #22230 script, its stored edge name and pick replaced.
fn lid_round_at(script: &Value, edge_name: &str, pick: [f64; 3]) -> Value {
    let mut script = script.clone();
    let fillet = script["commands"].as_array_mut().unwrap().iter_mut().find(|c| c["params"]["feature"]["id"] == 45).expect("the fillet");
    fillet["params"]["feature"]["edge_names"] = json!([edge_name]);
    fillet["params"]["feature"]["edges"] = json!([pick]);
    script
}

/// #22230: an extrude with a start offset names both its caps `top`, told apart only by where
/// they lie (`#1`, `#2`), and builds since #21762 number them the other way round from 0.47.0. A
/// round 0.47.0 saved on the lid's top edge, `F44:side:l1|F44:top#1` with its pick on that edge,
/// rounded the bottom edge: the number found the other cap, and the pick was not looked at. On the
/// body the pick was made on, the pick decides between edges told apart only by that number.
/// The lid's centre of mass at z 20.347 is 0.47.0's, from the issue. The rounds' z is the closed
/// form: the lid spans z 17.4 to 23.4, so a 3 mm round of its top edge is a quarter cylinder whose
/// axis lies at z 23.4 - 3 = 20.4, and the area centroid of a quarter circle of radius r lies 2r/pi
/// from its axis along each leg, so z 20.4 + 6/pi = 22.3099; at the bottom edge 40.8 - 22.3099 =
/// 18.4901. (The issue's 22.21 was the mesh's: two chords per quarter circle give
/// 20.4 + 3 cos(pi/8) (sin(pi/8) + sin(3pi/8)) / 2 = 22.2107.)
#[test]
fn a_round_saved_on_a_start_offset_caps_edge_stays_on_the_edge_it_was_picked_on() {
    let script: Value =
        serde_json::from_str(include_str!("../../../../examples/regressions/fillet_saved_on_start_offset_lid_top_edge.json")).unwrap();
    let at_z = |zs: &[f64], z: f64| zs.iter().all(|c| (c - z).abs() < 5e-3);
    let top_round = 20.4 + 6.0 / std::f64::consts::PI;
    let bottom_round = 40.8 - top_round;
    let (com, cylinders) = lid_rounds(&script, &[]);
    assert!((com - 20.347).abs() < 1e-3, "centre of mass z {com}");
    assert!(at_z(&cylinders, top_round), "{cylinders:?}");
    // It says that its name finds another edge; the same round by today's name does not.
    let says_so = |script: &Value| {
        let mut s = crate::session();
        s.run_script(script).unwrap();
        warning(&s, "LidTopRound").unwrap_or_default().contains(NAME_FINDS_ANOTHER_EDGE)
    };
    assert!(says_so(&script));
    assert!(!says_so(&lid_round_at(&script, "F44:side:l1|F44:top#2", [0.0, -37.1, 23.4])));

    // A pick on an edge named otherwise (the upright where line l1 meets arc a1) does not decide:
    // the name finds its edge, `top#1` the bottom cap now, as without the pick.
    let upright = lid_round_at(&script, "F44:side:l1|F44:top#1", [12.35, -37.1, 20.4]);
    let (_, cylinders) = lid_rounds(&upright, &[]);
    assert!(at_z(&cylinders, bottom_round), "{cylinders:?}");

    // A round named on the top edge as builds name it now (`top#2`), then the lid raised 6 mm: the
    // pick, not updated, lies on the bottom edge of the raised lid, an edge named alike but for its
    // number. The body moved since the pick, so the name decides and the round stays on the top
    // edge, 6 mm up.
    let named_now = lid_round_at(&script, "F44:side:l1|F44:top#2", [0.0, -37.1, 23.4]);
    let (com, cylinders) = lid_rounds(&named_now, &[("parting_z", "wall + pcb_below + pcb_above + 9 mm")]);
    assert!((com - 26.347).abs() < 1e-3, "centre of mass z {com}");
    assert!(at_z(&cylinders, top_round + 6.0), "{cylinders:?}");

    // The same round, the lid turned half a turn about the y axis through its box's centre by a
    // Move before it: the box is the one the pick was made on, but the pick, not updated, lies on
    // the other cap's edge, named alike but for its number. The body moved, so the name decides:
    // the round follows `top#2` down to the bottom edge (centre of mass at z 40.8 - 20.347).
    let mut turned = named_now.clone();
    let turn = json!({"command": "timeline.add", "params": {"feature": {
        "bodies": ["Lid"], "id": 50, "name": "TurnLid", "translate": ["0", "0", "0"], "rotate_axis": [0.0, 1.0, 0.0],
        "origin": ["0", "0", "20.4 mm"], "angle": "180 deg", "suppressed": false, "type": "move"}}});
    let commands = turned["commands"].as_array_mut().unwrap();
    let at = commands.iter().position(|c| c["params"]["feature"]["id"] == 45).expect("the fillet");
    commands.insert(at, turn);
    let (com, cylinders) = lid_rounds(&turned, &[]);
    assert!((com - 20.453).abs() < 1e-3, "centre of mass z {com}");
    assert!(at_z(&cylinders, bottom_round), "{cylinders:?}");
}

/// #23819: a placement of another body cannot change which saved lid edge is rounded.
#[test]
fn an_unrelated_body_mirror_does_not_disable_a_saved_rounds_repick() {
    let base: Value = serde_json::from_str(include_str!("../../../../examples/regressions/fillet_saved_on_start_offset_lid_top_edge.json")).unwrap();
    let (expected, _) = lid_rounds(&base, &[]);
    for before in [44, 45] {
        let mut script = base.clone();
        let commands = script["commands"].as_array_mut().unwrap();
        let at = commands.iter().position(|c| c["params"]["feature"]["id"] == before).unwrap();
        commands.insert(
            at,
            json!({"command": "timeline.add", "params": {"feature": {
            "centred": true, "corner": [200.0, 0.0, 5.0], "height": "10", "id": 90,
            "length": "10", "name": "Dummy", "operation": "new_body", "body_names": ["Dummy"],
            "suppressed": false, "type": "box", "width": "10"}}}),
        );
        commands.insert(
            at + 1,
            json!({"command": "timeline.add", "params": {"feature": {
            "bodies": ["Dummy"], "body_names": ["Dummy (2)"], "features": [], "id": 91,
            "name": "DummyMirror", "plane": {"name": "YZ", "type": "origin"}, "suppressed": false, "type": "mirror"}}}),
        );
        let (actual, _) = lid_rounds(&script, &[]);
        // The disjoint dummy and its copy contribute no material to Lid: its exact mass
        // moment and volume, hence their ratio, must equal the run without those bodies.
        assert!((actual - expected).abs() < 1e-9, "before {before}: {actual} != {expected}");
    }
}

/// A placement of the picked body still overrides a saved box that happens not to change.
#[test]
fn the_lids_own_move_still_disables_a_saved_rounds_repick() {
    let base: Value = serde_json::from_str(include_str!("../../../../examples/regressions/fillet_saved_on_start_offset_lid_top_edge.json")).unwrap();
    let (expected, _) = lid_rounds(&base, &[]);
    let mut turned = lid_round_at(&base, "F44:side:l1|F44:top#2", [0.0, -37.1, 23.4]);
    let commands = turned["commands"].as_array_mut().unwrap();
    let at = commands.iter().position(|c| c["params"]["feature"]["id"] == 45).unwrap();
    commands.insert(
        at,
        json!({"command": "timeline.add", "params": {"feature": {
        "bodies": ["Lid"], "id": 50, "name": "TurnLid", "translate": ["0", "0", "0"], "rotate_axis": [0.0, 1.0, 0.0],
        "origin": ["0", "0", "20.4 mm"], "angle": "180 deg", "suppressed": false, "type": "move"}}}),
    );
    let (actual, _) = lid_rounds(&turned, &[]);
    // Rotation about z=20.4 maps each mass element's z to 40.8-z, so its centroid
    // is the reflection of the base run's top round when the stored name follows the body.
    assert!((actual - (40.8 - expected)).abs() < 1e-9, "{actual} != {}", 40.8 - expected);
}

/// A rod (radius 3 about y 15, z 10, from x 10 to 30) through a plate joined over it, from z 8 to
/// 12: the plate's extrude has a start offset, so both its caps are `top`, and they border faces of
/// the same features, so they are told apart only by where they lie (`#1` at z 8, `#2` at z 12),
/// as are the rod's side above the plate and below it. Each cap meets the rod's side along two
/// lines (`~1`, `~2`, at y 15 -/+ sqrt(5)); the upper cap meets only the side above the plate. A
/// round on the upper cap's line at y 15 + sqrt(5) (its middle at x 20), as built now ("Round").
/// Returns the session, the plate's and the round's feature ids.
fn rod_through_offset_plate() -> (Session, u64, u64) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "RodSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [15, 10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "RodSketch", "distance": 20, "start_offset": 10, "name": "Rod", "body_name": "Part"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PlateSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "PlateSketch", "distance": 4, "start_offset": 8, "operation": "join", "targets": ["Part"], "name": "Plate"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [rod_line(1.0)], "radius": 1, "name": "Round"}));
    let (plate, round) = (id(&s, "Plate"), id(&s, "Round"));
    (s, plate, round)
}

/// The middle of the line where the rod of [`rod_through_offset_plate`] leaves the plate's upper
/// cap, on the side of `side` (+1: y 15 + sqrt(5), -1: y 15 - sqrt(5)).
fn rod_line(side: f64) -> [f64; 3] {
    [20.0, 15.0 + side * 5f64.sqrt(), 12.0]
}

/// The design of [`rod_through_offset_plate`] saved with its round's edge stored as `edge_name`
/// and picked at `pick`, opened again.
fn rod_round_reopened(s: &Session, edge_name: &str, pick: [f64; 3]) -> Session {
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let round = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Round").expect("the round");
    round["edge_names"] = json!([edge_name]);
    round["edges"] = json!([pick]);
    crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap())
}

/// #22418: a design saved by a build that numbered an extrude's two like-named caps the other way
/// round (the flange of #18324, saved by 0.43.0, whose two `bottom` caps trade numbers since
/// #21762) stores a round on the upper cap's edge with the lower cap's number. The lower cap does
/// not meet the face on the edge's other side, so that name finds no edge at all, where #22230's
/// name found the other cap's edge. On the body it was picked on, the pick, on the one edge named
/// alike but for its faces' numbers, decides; a pick on an edge named otherwise (the other line,
/// `~1` for `~2`) still asks for the edge again.
#[test]
fn a_round_saved_with_the_other_caps_number_finds_its_edge_at_its_pick() {
    let (mut s, plate, round) = rod_through_offset_plate();
    assert_eq!(error(&s, "Round"), None);
    let stored = s.doc.find_feature("Round").unwrap().edge_names.first().cloned().unwrap_or_default();
    let (upper, lower) = (format!("F{plate}:top#2"), format!("F{plate}:top#1"));
    assert!((stored.starts_with(&format!("{upper}|")) || stored.contains(&format!("|{upper}~"))) && stored.ends_with("~2"), "{stored}");
    // Rounded on the upper cap's line, not the lower's: a point 0.05 from the line along the
    // bisector of the corner, which the round (radius 1) fills out to 1 / sin(half) - 1, about
    // 0.095. The rod's wall leaves the cap leaning back over the rod at acos(2 / 3) to the cap's
    // plane (its normal there is (sqrt(5), 2) / 3 in y, z), so the corner outside it opens
    // 180 deg - acos(2 / 3). The lower cap's line is the mirror image in z 10.
    let half = (std::f64::consts::PI - (2.0f64 / 3.0).det_acos()) / 2.0;
    let [x, y, z] = rod_line(1.0);
    let (up, down) = ([x, y + 0.05 * half.det_cos(), z + 0.05 * half.det_sin()], [x, y + 0.05 * half.det_cos(), 20.0 - z - 0.05 * half.det_sin()]);
    let rounded = |s: &Session| solid_at(s, up) && !solid_at(s, down);
    assert!(rounded(&s), "{:?}", names(&s, "Part"));
    assert!(names(&s, "Part").iter().any(|(n, _)| *n == format!("F{round}:blend({stored})")), "{:?}", names(&s, "Part"));
    // Before the round (the edge it rounds still there), no edge has the name with the lower
    // cap's number.
    let saved = stored.replacen(&format!("{upper}|"), &format!("{lower}|"), 1).replacen(&format!("|{upper}~"), &format!("|{lower}~"), 1);
    assert_ne!(saved, stored);
    run(&mut s, "timeline.roll_to", json!({"feature": "Plate"}));
    let edges = run(&mut s, "model.edges", json!({"body": "Part"}));
    run(&mut s, "timeline.roll_to", json!({}));
    let edge_names: Vec<&str> = edges["edges"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str()).collect();
    assert!(edge_names.contains(&stored.as_str()) && !edge_names.contains(&saved.as_str()), "{saved} in {edge_names:?}");

    // Saved with the lower cap's number, picked on the edge: the round is on that edge again.
    let reopened = rod_round_reopened(&s, &saved, rod_line(1.0));
    assert_eq!(error(&reopened, "Round"), None);
    assert!(rounded(&reopened), "{:?}", names(&reopened, "Part"));
    assert!(has_volume(&reopened, "Part", volume_of(&s, "Part")), "{} {}", volume_of(&reopened, "Part"), volume_of(&s, "Part"));
    // It says that only the pick finds the edge; saved with today's name, it does not.
    assert!(warning(&reopened, "Round").unwrap_or_default().contains(NAME_FINDS_NO_EDGE), "{:?}", warning(&reopened, "Round"));
    assert_eq!(warning(&rod_round_reopened(&s, &stored, rod_line(1.0)), "Round"), None);

    // The same name picked on the other line (`~1`): named otherwise, so the pick does not decide.
    let elsewhere = rod_round_reopened(&s, &saved, rod_line(-1.0));
    assert_eq!(reselect(&elsewhere, "Round").as_deref(), Some(saved.as_str()));
}

/// #6310: builds about 0.21 numbered the two pieces of a round wall cut by two flats twice
/// (`F2:side:l3#1#1`, `F2:side:l3#1#2`), and they have one number now. A chamfer saved so is on its
/// edges again when the design opens: its picks lie on them.
/// A bar of radius 5 and length 20 with flats at y -3 and 3 has the lower flat's long edges at
/// z -4 and 4.
#[test]
fn a_chamfer_saved_on_pieces_numbered_twice_finds_its_edges_at_its_picks() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Half"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, 0], "p1": [10, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Half", "axis": "X", "angle": 360, "operation": "new_body", "name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Middle"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, -3], "p1": [12, 3]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Middle", "distance": 20, "direction": "symmetric", "operation": "intersect", "name": "Flats"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, -3, -4], [0, -3, 4]], "distance": 0.5, "tangent_chain": false, "name": "Ch"}));
    assert_eq!(error(&s, "Ch"), None);
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let chamfer = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Ch").expect("the chamfer");
    assert_eq!(chamfer["edge_names"], json!(["F2:side:l3#1|F4:side:l1", "F2:side:l3#2|F4:side:l1"]));
    chamfer["edge_names"] = json!(["F2:side:l3#1#1|F4:side:l1", "F2:side:l3#1#2|F4:side:l1"]);
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    assert_eq!(error(&reopened, "Ch"), None);
    assert!(has_volume(&reopened, "Body1", volume_of(&s, "Body1")), "{} {}", volume_of(&reopened, "Body1"), volume_of(&s, "Body1"));
    // Both edges are cut, not just the volume alike: a point of the bar next to each is gone.
    for z in [-3.95, 3.95] {
        assert!(!solid_at(&reopened, [0.0, -2.98, z]), "the edge at z {z} is not chamfered");
    }
}

/// The design of `s` saved with changes `edit` makes to its chamfer "Ch" and its pattern "Copies",
/// opened again.
fn copies_chamfer_reopened(s: &Session, edit: impl Fn(&mut Value, &mut Value)) -> Session {
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = doc["features"].as_array_mut().unwrap();
    let mut take = |name: &str| {
        let at = features.iter().position(|f| f["name"] == name).unwrap_or_else(|| panic!("{name}"));
        (at, features[at].take())
    };
    let ((ch, mut chamfer), (row, mut copies)) = (take("Ch"), take("Copies"));
    edit(&mut chamfer, &mut copies);
    (features[ch], features[row]) = (chamfer, copies);
    crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap())
}

/// Whether the chamfer "Ch" warns that its edge, stored as `name`, was found where it lies and not by
/// its name.
fn ch_found_by_geometry(s: &Session, name: &str) -> bool {
    warning(s, "Ch").is_some_and(|w| w.contains(&format!("edge `{name}` was found by geometry, not exact history; check it")))
}

/// #38673: up to 0.63.0 the round of a patterned copy could be stored by its number among the
/// faces of the pattern's result (`F11:face:40|F2:top`), and history names it now. A chamfer saved
/// so on the round's top edge is on that edge again, and says to check it: its pick lies on that
/// edge alone, between a face of the pattern and the face the name still gives. The part is the
/// issue's with one rib to a slot and two slots.
#[test]
fn a_chamfer_saved_on_a_copied_rounds_numbered_face_finds_its_edge_at_its_pick() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PlateSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-60, -45], "p1": [60, 45]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "PlateSketch", "distance": 8, "operation": "new_body", "name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SlotSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-54, -36], "p1": [-34, 36]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "SlotSketch", "distance": 8, "operation": "cut", "name": "Slot"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "RibSketch"}));
    for points in [[[-52.5, -2.0], [-54.0, -2.0]], [[-54.0, -2.0], [-54.0, 2.0]], [[-54.0, 2.0], [-52.5, 2.0]]] {
        run(&mut s, "sketch.line", json!({"points": points, "closed": false}));
    }
    run(&mut s, "sketch.arc.three_point", json!({"start": [-52.5, 2], "end": [-52.5, -2], "through": [-50.5, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "RibSketch", "distance": 8, "operation": "join", "name": "Rib"}));
    run(&mut s, "solid.fillet", json!({"body": "Body1", "edges": [[-54, -2, 4], [-54, 2, 4]], "radius": 3, "tangent_chain": false, "name": "Roots"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Slot", "Rib", "Roots"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 29, "name": "Copies"}),
    );
    // The copied round (radius 3) touches the slot's wall at x -25 and the rib's end (radius 2 about
    // x -23.5, y 0), so its axis is at x -22, 2 + 3 from the rib's: y sqrt(25 - 1.5^2) = sqrt(22.75).
    // The issue's pick is on the top edge, 3 from the axis but for its three decimals. The corner
    // 0.1 outside the round and 0.1 below the top is what a 0.6 chamfer there takes off
    // (0.1 + 0.1 < 0.6); it stays on the round across the rib (-y) and on the first slot's (x - 29).
    let pick = [-24.419, 2.995, 8.0];
    let axis = [-22.0, 22.75f64.sqrt()];
    let out = 3.1 / 3.0;
    let corner = [axis[0] + out * (pick[0] - axis[0]), axis[1] + out * (pick[1] - axis[1]), 7.9];
    let corners = [corner, [corner[0], -corner[1], corner[2]], [corner[0] - 29.0, corner[1], corner[2]]];
    let solid = |s: &Session| corners.map(|p| solid_at(s, p));
    assert_eq!(solid(&s), [true; 3]);
    run(&mut s, "solid.chamfer", json!({"body": "Body1", "edges": [pick], "distance": 0.6, "tangent_chain": false, "name": "Ch"}));
    assert_eq!(error(&s, "Ch"), None);
    assert_eq!(solid(&s), [false, true, true]);
    let (top, copies) = (format!("F{}:top", id(&s, "Plate")), id(&s, "Copies"));
    let now = s.doc.find_feature("Ch").unwrap().edge_names.first().cloned().unwrap_or_default();
    assert!(now.contains(&format!("F{copies}:blend(")) && now.contains(&top), "{now}");
    // Opened by the name it has today, the chamfer has no such note.
    let today = copies_chamfer_reopened(&s, |_, _| ());
    assert_eq!(error(&today, "Ch"), None);
    assert!(!warning(&today, "Ch").unwrap_or_default().contains("found by geometry"), "{:?}", warning(&today, "Ch"));

    let saved = format!("F{copies}:face:40|{top}");
    let reopened = copies_chamfer_reopened(&s, |chamfer, _| chamfer["edge_names"] = json!([saved]));
    assert_eq!(error(&reopened, "Ch"), None);
    assert!(ch_found_by_geometry(&reopened, &saved), "{:?}", warning(&reopened, "Ch"));
    assert_eq!(solid(&reopened), [false, true, true]);
    assert!(has_volume(&reopened, "Body1", volume_of(&s, "Body1")), "{} {}", volume_of(&reopened, "Body1"), volume_of(&s, "Body1"));

    // Saved as an edge that ran straight along x, it was not this arc: the chamfer asks for its edge.
    let along = copies_chamfer_reopened(&s, |chamfer, _| {
        chamfer["edge_names"] = json!([saved]);
        chamfer["edge_refs"][0]["dir"] = json!([1, 0, 0]);
    });
    assert_eq!(reselect(&along, "Ch").as_deref(), Some(saved.as_str()));
}

/// A 100 x 40 x 10 plate with a 10 x 10 boss, `height` high, at x 10, y 15 and two copies of it at
/// x 40 and 70 ("Copies"), and a chamfer of `size` on the edge at `pick`.
fn boss_copies_chamfered(height: f64, size: f64, pick: [f64; 3]) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Body1", "name": "Plate"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [10, 15, 10], "length": 10, "width": 10, "height": height, "operation": "join", "targets": ["Body1"], "name": "Boss"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Boss"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30, "name": "Copies"}));
    run(&mut s, "solid.chamfer", json!({"body": "Body1", "edges": [pick], "distance": size, "tangent_chain": false, "name": "Ch"}));
    assert_eq!(error(&s, "Ch"), None);
    s
}

/// #38673: a pick decides for a numbered face of a pattern only with the rest of the reference
/// behind it. Otherwise, and where the edge is gone, the chamfer still asks for its edge.
#[test]
fn a_chamfer_saved_on_a_copys_numbered_face_never_takes_an_edge_its_reference_does_not_fit() {
    let s = boss_copies_chamfered(5.0, 1.0, [46.0, 15.0, 15.0]);
    let (boss, copies) = (id(&s, "Boss"), id(&s, "Copies"));
    let top = |copy: u32| format!("F{boss}:+z@F{copies}.{copy}");
    let numbered = |k: u32| format!("F{copies}:face:{k}");
    // Plate 100 x 40 x 10, three bosses 10 x 10 x 5, less the 1 x 1 / 2 corner along 10.
    let want = 40000.0 + 3.0 * 500.0 - 5.0;
    // The corner of the first boss, of its first and of its second copy.
    let cut = |s: &Session| [16.0, 46.0, 76.0].map(|x| !solid_at(s, [x, 15.2, 14.8]));
    assert!(has_volume(&s, "Body1", want) && cut(&s) == [false, true, false], "{}", volume_of(&s, "Body1"));

    // One face by its number, or both.
    for name in [format!("{}|{}", numbered(12), top(1)), format!("{}|{}", numbered(12), numbered(13))] {
        let t = copies_chamfer_reopened(&s, |chamfer, _| chamfer["edge_names"] = json!([name]));
        assert_eq!(error(&t, "Ch"), None, "{name}");
        assert!(ch_found_by_geometry(&t, &name), "{name}: {:?}", warning(&t, "Ch"));
        assert!(has_volume(&t, "Body1", want) && cut(&t) == [false, true, false], "{name}: {}", volume_of(&t, "Body1"));
    }

    let on = [46.0, 15.0, 15.0];
    let (along, still) = ([1.0, 0.0, 0.0], [100.0, 40.0, 15.0]);
    let saved = format!("{}|{}", numbered(12), top(1));
    for (why, name, pick, dir, max) in [
        ("the other face is another copy's", format!("{}|{}", numbered(12), top(2)), on, along, still),
        ("the numbered face is the boss's own, not a copy's", format!("F{boss}:face:12|{}", top(1)), on, along, still),
        ("one face twice", format!("{}|{}", numbered(12), numbered(12)), on, along, still),
        ("1 mm off the edge", saved.clone(), [46.0, 15.0, 14.0], along, still),
        ("at the edge's end", saved.clone(), [50.0, 15.0, 15.0], along, still),
        ("the edge runs another way", saved.clone(), on, [0.0, 1.0, 0.0], still),
        ("the edge picked was curved", saved.clone(), on, [0.0; 3], still),
        ("the body was taller", saved, on, along, [100.0, 40.0, 20.0]),
    ] {
        let t = copies_chamfer_reopened(&s, |chamfer, _| {
            chamfer["edge_names"] = json!([name]);
            chamfer["edges"] = json!([pick]);
            chamfer["edge_refs"][0]["dir"] = json!(dir);
            chamfer["edge_refs"][0]["max"] = json!(max);
        });
        assert_eq!(reselect(&t, "Ch").as_deref(), Some(name.as_str()), "{why}: {:?}", error(&t, "Ch"));
        assert_eq!(cut(&t), [false; 3], "{why}");
    }

    // The second copy is gone with its edge, and the body's box is as it was.
    let s = boss_copies_chamfered(5.0, 1.0, [76.0, 15.0, 15.0]);
    let gone = format!("{}|{}", numbered(17), top(2));
    let t = copies_chamfer_reopened(&s, |chamfer, copies| {
        chamfer["edge_names"] = json!([gone]);
        copies["pattern"]["count1"] = json!("2");
    });
    assert_eq!(reselect(&t, "Ch").as_deref(), Some(gone.as_str()), "{:?}", error(&t, "Ch"));

    // Bosses 0.1 high: the edge at a boss's foot is within a pick's reach too (0.2 % of the
    // body's size, over 100 long), so the point does not tell which edge was picked.
    let s = boss_copies_chamfered(0.1, 0.05, [46.0, 15.0, 10.1]);
    let either = format!("{}|{}", numbered(12), numbered(13));
    let t = copies_chamfer_reopened(&s, |chamfer, _| chamfer["edge_names"] = json!([either]));
    assert_eq!(reselect(&t, "Ch").as_deref(), Some(either.as_str()), "{:?}", error(&t, "Ch"));
}

/// #38673: a chamfer on the edge where the first copy of a boss stands on the plate, saved with the
/// copy's face by its number, and the pattern respaced from 3 at 30 to 5 at 15. The first copy moves
/// from x 40 to x 25 and the second one comes to stand at x 40, in the same box, with its edge at the
/// pick. The plate's top is every copy's, so nothing saved tells the two edges apart: the chamfer
/// takes the edge at the pick and says to check it. By today's name it goes with the first copy,
/// without a note.
#[test]
fn a_chamfer_saved_on_a_copys_numbered_face_says_to_check_its_edge_when_the_pattern_is_respaced() {
    let s = boss_copies_chamfered(5.0, 1.0, [46.0, 15.0, 10.0]);
    let saved = format!("F{}:face:40|F{}:+z", id(&s, "Copies"), id(&s, "Plate"));
    // The chamfer fills the corner in front of a boss: its first copy's (x 25 to 35), its second's
    // (x 40 to 50).
    let filled = |s: &Session| [31.0, 46.0].map(|x| solid_at(s, [x, 14.8, 10.2]));
    assert_eq!(filled(&s), [false, true]);
    // The plate, five bosses 10 x 10 x 5, and the 1 x 1 / 2 corner along 10.
    let want = 40000.0 + 5.0 * 500.0 + 5.0;
    for (name, at) in [(None, [true, false]), (Some(saved.as_str()), [false, true])] {
        let t = copies_chamfer_reopened(&s, |chamfer, copies| {
            if let Some(name) = name {
                chamfer["edge_names"] = json!([name]);
            }
            copies["pattern"]["count1"] = json!("5");
            copies["pattern"]["spacing1"] = json!("15 mm");
        });
        assert_eq!(error(&t, "Ch"), None, "{name:?}");
        assert!(has_volume(&t, "Body1", want), "{name:?}: {}", volume_of(&t, "Body1"));
        assert_eq!(filled(&t), at, "{name:?}");
        let note = warning(&t, "Ch").unwrap_or_default();
        assert_eq!(note.contains("found by geometry"), name.is_some(), "{name:?}: {note}");
    }
}

/// The volumes of the design's bodies, by name.
fn volumes(s: &Session) -> Vec<(String, f64)> {
    let st = s.model.state();
    st.bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
}

/// Whether the four vertical corners of the box `lo`..`hi` are rounded halfway up `z`.
fn corners_rounded(s: &Session, lo: [f64; 2], hi: [f64; 2], z: f64) -> bool {
    let e = 0.2;
    [[lo[0] + e, lo[1] + e], [hi[0] - e, lo[1] + e], [hi[0] - e, hi[1] - e], [lo[0] + e, hi[1] - e]].iter().all(|[x, y]| !solid_at(s, [*x, *y, z]))
}

/// A 50 mm square box of parametric `height`, and a 10 mm box sketched on its top: two bodies.
fn stacked_boxes(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "height", "expression": "40 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Low"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-25, -25], "p1": [25, 25]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": "height", "name": "Lower"}));
    run(s, "sketch.create", json!({"plane": {"face": [0, 0, 40]}, "name": "High"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-25, -25], "p1": [25, 25]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10, "operation": "new", "name": "Upper"}));
    assert_eq!(s.model.state().bodies.len(), 2);
}

/// Every feature evaluated without an error or a warning.
fn all_clean(s: &Session, when: &str) {
    for f in &s.doc.features {
        let r = s.model.result(f.id);
        assert_eq!(r.and_then(|r| r.error.clone()), None, "{} {when}", f.name);
        assert_eq!(r.and_then(|r| r.warning.clone()), None, "{} {when}", f.name);
    }
}

/// Two stacked boxes, the lower one of parametric height, the vertical edges of each rounded by
/// its own fillet (or by one fillet for all eight). Raising the lower box puts the upper box's
/// picks (z = 45) on the lower box's rounded corners: the upper box's rounds stay on the upper
/// box, found by their names, not moved onto the lower box's already rounded edges.
#[test]
fn rounds_on_stacked_boxes_stay_on_their_own_box_when_the_lower_one_grows() {
    for one_feature in [false, true] {
        let mut s = crate::session();
        stacked_boxes(&mut s);
        let low = json!([[-25, -25, 20], [25, -25, 20], [25, 25, 20], [-25, 25, 20]]);
        let high = json!([[-25, -25, 45], [25, -25, 45], [-25, 25, 45], [25, 25, 45]]);
        if one_feature {
            let all: Vec<Value> = low.as_array().unwrap().iter().chain(high.as_array().unwrap()).cloned().collect();
            run(&mut s, "solid.fillet", json!({"edges": all, "radius": 2, "name": "Rounds"}));
        } else {
            run(&mut s, "solid.fillet", json!({"edges": low, "radius": 2, "name": "RoundLow"}));
            run(&mut s, "solid.fillet", json!({"edges": high, "radius": 2, "name": "RoundHigh"}));
        }
        for height in [40.0, 50.0, 47.0, 45.0, 30.0] {
            change(&mut s, "height", &format!("{height} mm"));
            let when = format!("at height {height} ({one_feature})");
            assert_eq!(s.model.state().bodies.len(), 2, "{when}");
            assert!(corners_rounded(&s, [-25.0, -25.0], [25.0, 25.0], height / 2.0), "lower box {when}: {:?}", volumes(&s));
            assert!(corners_rounded(&s, [-25.0, -25.0], [25.0, 25.0], height + 5.0), "upper box {when}: {:?}", volumes(&s));
            // Nothing else rounded: the edges where the boxes meet stay sharp.
            assert!(solid_at(&s, [0.0, -24.9, height - 0.1]), "a top edge of the lower box was rounded {when}");
            assert!(solid_at(&s, [0.0, -24.9, height + 0.1]), "a bottom edge of the upper box was rounded {when}");
            all_clean(&s, &when);
        }
    }
}

/// Two bodies from one extrude (two profiles), all eight vertical edges rounded in one fillet:
/// each edge is rounded on its own body, never moved onto the first body.
#[test]
fn one_fillet_over_two_bodies_of_one_extrude_rounds_each_body_s_own_edges() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [45, 0], "p1": [85, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "h", "profiles": [0, 1], "operation": "new", "name": "Pair"}));
    assert_eq!(s.model.state().bodies.len(), 2);
    let edges = json!([[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10], [45, 0, 10], [85, 0, 10], [85, 30, 10], [45, 30, 10]]);
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 2, "name": "Rounds"}));
    let check = |s: &Session, z: f64, when: &str| {
        assert!(corners_rounded(s, [0.0, 0.0], [40.0, 30.0], z), "first body {when}: {:?}", volumes(s));
        assert!(corners_rounded(s, [45.0, 0.0], [85.0, 30.0], z), "second body {when}: {:?}", volumes(s));
        // Nothing else rounded: the top edges stay sharp.
        assert!(solid_at(s, [20.0, 0.1, 2.0 * z - 0.1]) && solid_at(s, [65.0, 0.1, 2.0 * z - 0.1]), "a top edge was rounded {when}");
        assert_eq!(error(s, "Rounds"), None, "{when}");
        assert_eq!(warning(s, "Rounds"), None, "{when}");
    };
    check(&s, 10.0, "when made");
    change(&mut s, "h", "30 mm");
    check(&s, 15.0, "after h changed");
}

/// One fillet over a vertical edge of each of two stacked boxes. A build before blends were split
/// by body named the upper box's edge after the lower box's nearest edge (its top front edge),
/// which was rounded instead. The pick (outside the box the name was recorded on) shows that name
/// is not the upper box's edge: the fillet fails, asking for that edge again, and rounds nothing.
#[test]
fn one_fillet_over_stacked_boxes_saved_named_on_the_lower_asks_for_the_upper_edge_again() {
    let mut s = crate::session();
    stacked_boxes(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[25, -25, 20], [-25, -25, 45]], "radius": 2, "name": "Rounds"}));
    let check = |s: &Session, when: &str| {
        assert!(!solid_at(s, [24.8, -24.8, 20.0]), "lower box's edge not rounded {when}");
        assert!(!solid_at(s, [-24.8, -24.8, 45.0]), "upper box's edge not rounded {when}");
        assert!(solid_at(s, [0.0, -24.9, 39.9]), "the lower box's top front edge was rounded {when}");
        all_clean(s, when);
    };
    check(&s, "when made");
    let f = id(&s, "Rounds");
    let names = s.doc.feature(f).unwrap().edge_names.clone();
    let upper = format!("F{}:", id(&s, "Upper"));
    assert!(names[1].starts_with(&upper), "the upper box's edge is named on the upper box: {names:?}");
    // As an older build saved it: both edges named and referenced on the lower box.
    let before = s.model.state_before(f);
    let lower = before.bodies.iter().find(|b| b.feature == id(&s, "Lower")).unwrap().clone();
    let old_names = solidcraft_doc::naming::edge_names_at(&lower, &[Vec3::new(25.0, -25.0, 20.0), Vec3::new(-25.0, -25.0, 45.0)]);
    assert!(old_names[1].contains("top"), "{old_names:?}");
    let old_refs =
        solidcraft_doc::edge_refs(&before, &Some(lower.name.clone().into()), &[Vec3::new(25.0, -25.0, 20.0), Vec3::new(-25.0, -25.0, 45.0)]);
    let feature = s.doc_mut().feature_mut(f).unwrap();
    feature.edge_names = old_names.clone();
    feature.edge_refs = old_refs;
    s.refresh();
    assert_eq!(reselect(&s, "Rounds").as_ref(), old_names.get(1));
    assert!(solid_at(&s, [24.8, -24.8, 20.0]) && solid_at(&s, [-24.8, -24.8, 45.0]), "nothing is rounded");
}

/// A round saved on a whole closed edge builds again where a whole-turn revolve join's turned
/// seam split that edge (#21997): the join turns its tool off the body's seam, and the turned
/// seam vertex lands on the closed edge where the ring's outer surface meets the joined wedge's
/// base, splitting it into numbered pieces. The saved whole-edge name finds the pieces that join
/// back into that one closed curve, and every piece is rounded. A pick on another edge still
/// asks for the saved edge again, and rounds nothing.
#[test]
fn a_round_saved_on_a_whole_closed_edge_builds_again_where_a_seam_split_it() {
    let mut s = crate::session();
    // A ring (outer radius 30) and a wedge joined on with a corner of its profile exactly on the
    // ring's outer surface: the corner's circle, at radius 30 and z -5, is the edge that splits.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "A"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [30, 0], [30, 20], [10, 20]], "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, -5], [0, 25]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "A", "profiles": [0], "axis": {"type": "sketch_line", "curve": "l5"}, "angle": "360 deg", "operation": "new", "name": "Ring", "body_name": "Body1"}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "B"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 5], [34, 5], [34, 12], [27, 12]], "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, -5], [0, 25]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "B", "profiles": [0], "axis": {"type": "sketch_line", "curve": "l5"}, "angle": "360 deg", "operation": "join", "name": "Wedge"}),
    );
    // A round of 1 mm on both pieces of the split circle, as a pick made today stores it: the
    // pieces meet at the seams (angle 0 and 0.5 rad), and each pick sits between them.
    let on_circle = |angle: f64| [30.0 * angle.det_cos(), 30.0 * angle.det_sin(), -5.0];
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let sharp = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [on_circle(std::f64::consts::PI), on_circle(0.25)], "radius": 1, "name": "Round"}));
    assert_eq!(error(&s, "Round"), None);
    let names = s.doc.feature(id(&s, "Round")).unwrap().edge_names.clone();
    let whole = match names[0].rsplit_once('~') {
        Some((stem, number)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => stem,
        _ => panic!("the round's edges are not numbered pieces: {names:?}"),
    };
    assert_eq!(names, [format!("{whole}~1"), format!("{whole}~2")], "the seam split the circle into two pieces");
    // The corner is concave, so the round on both pieces adds material.
    let both_pieces = volume(&mut s);
    assert!(both_pieces > sharp + 0.1, "the round on both pieces adds material: {sharp} -> {both_pieces}");
    // As a design saved before the split stored it: one whole-edge name and one pick on it.
    let mut reopen = |picks: Vec<[f64; 3]>| {
        let round = id(&s, "Round");
        let feature = s.doc_mut().feature_mut(round).unwrap();
        feature.edge_names = vec![whole.to_string()];
        feature.edge_refs = Vec::new();
        let solidcraft_doc::FeatureKind::Fillet { edges, .. } = &mut feature.kind else { panic!("Round is not a fillet") };
        *edges = picks.iter().map(|p| solidcraft_doc::Position(Vec3::new(p[0], p[1], p[2]))).collect();
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        cold
    };
    let mut cold = reopen(vec![on_circle(std::f64::consts::PI)]);
    assert_eq!(error(&cold, "Round"), None, "the whole-edge name finds the pieces of the split circle");
    assert_eq!(reselect(&cold, "Round"), None);
    let whole_edge = volume(&mut cold);
    assert!(
        (whole_edge - both_pieces).abs() < 1e-6 * both_pieces,
        "the whole-edge name rounds the same as both pieces: {both_pieces} vs {whole_edge}"
    );
    assert!(warning(&cold, "Round").as_deref().is_some_and(|w| w.contains("2 pieces")), "{:?}", warning(&cold, "Round"));
    // A pick on the ring's top rim, an edge the saved name never named: the reference asks for
    // the saved edge again, and nothing is rounded.
    let mut cold = reopen(vec![[-30.0, 0.0, -20.0]]);
    assert_eq!(reselect(&cold, "Round").as_deref(), Some(whole));
    assert!((volume(&mut cold) - sharp).abs() < 1e-6 * sharp, "nothing is rounded");
}

/// A shell opened by a point pick on a bar's end face keeps opening that face when a parameter
/// edit moves the bar so the stored point no longer lies on it (it now lies on the bottom face).
/// The point is moved onto the named face clear of its edges: the face's nearest point to the old
/// pick is on the edge it shares with the bottom face, where a pick finds both faces (#2531).
#[test]
fn a_shell_point_pick_moved_off_its_face_reopens_only_that_face() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "100 mm", "unit": "mm"}));
    run(&mut s, "parameters.add", json!({"name": "Y0", "expression": "5 mm", "unit": "mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 5], "p1": [100, 25]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["origin", "l1.start"], "mode": "vertical"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "vertical", "value": "Y0"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "L"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l4"], "type": "length", "value": "20 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": "20 mm", "operation": "new", "body_name": "Bar"}));
    run(&mut s, "solid.shell", json!({"faces": [[100, 15, 10]], "thickness": "2 mm", "direction": "inside", "body": "Bar", "name": "Shell"}));
    change(&mut s, "L", "150 mm");
    change(&mut s, "Y0", "15 mm");
    assert_eq!(error(&s, "Shell"), None);
    let state = s.model.state();
    let bar = state.body("Bar").expect("the shelled bar");
    let volume = solidcraft_kernel::measure(&bar.body).expect("measure").volume;
    // 150 x 20 x 20 open at x = 150 only: 60000 - 148 * 16 * 16.
    assert!((volume - 22112.0).abs() < 1e-3, "{volume}");
    assert_eq!(bar.body.face_count(), 11);
    assert!(solid_at(&s, [100.0, 16.0, 10.0]), "the bottom face stays closed");
    assert!(!solid_at(&s, [149.0, 25.0, 10.0]), "the end at x = 150 is open");
}

/// A two-distance chamfer of a plate's bottom front edge running 220 up the front face, past the
/// 85 mm where the plate's sides start to taper (rig fillets/5181): the chamfer takes up the front
/// face's straight side edges too, and lies between their faces, but it is made from the picked
/// edge alone. Its one face has the picked edge's name everywhere on it (it was named after the
/// left side's edge, l6, the first edge it took up).
#[test]
fn a_chamfer_running_past_the_side_edges_it_takes_up_is_named_by_its_edge() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Bracket"}));
    let taper = 30.675635228421154;
    run(&mut s, "sketch.line", json!({"points": [[-50, 0], [50, 0], [50, 85], [taper, 222.5], [-taper, 222.5], [-50, 85]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bracket", "distance": 23, "body_name": "Bracket"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 0, 0]], "distance": 220, "distance2": 11}));
    let blends: Vec<String> = names(&s, "Bracket").into_iter().map(|(n, _)| n).filter(|n| n.starts_with("F3:blend(")).collect();
    assert_eq!(blends, vec!["F3:blend(F2:side:l1|F2:start)".to_string()]);
    // On the chamfer's plane, through (x, -11, 0) and (x, 0, 220): below and above z = 85.
    let on = |z: f64| Vec3::new(0.0, -11.0 * (1.0 - z / 220.0), z);
    let at = solidcraft_doc::naming::face_names_at(&s.model.state(), &[on(40.0), on(150.0)]);
    assert_eq!(at, vec![blends[0].clone(), blends[0].clone()]);
}

/// A line extruded into a surface and thickened into a slab. Every face of the slab is named
/// from that history, and a sketch on the offset face attaches and follows the thickness (#7641).
#[test]
fn a_sketch_on_a_thickened_surface_follows_the_face() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "thick", "expression": "2 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": ["l1"], "distance": 30, "body_name": "Sheet"}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": "thick", "body_name": "Slab"}));
    // The offset face is the copy at y = -2. Its frame is X and Z, origin on that plane.
    let made = run(&mut s, "sketch.create", json!({"plane": {"face": [30.0, -2.0, 10.0]}, "name": "OnFace"}));
    assert_eq!(made["attachment"], "exact_face", "{made}");
    let named = names(&s, "Slab");
    assert!(named.iter().all(|(_, exact)| *exact), "a thickened face must keep exact history: {named:?}");
    // Kept face keeps the sheet's name; the offset and the edge walls are the thicken feature's.
    assert!(named.iter().any(|(n, _)| n == "F2:side:l1"), "{named:?}");
    assert!(named.iter().any(|(n, _)| n == "F3:inner(F2:side:l1)"), "{named:?}");
    assert_eq!(named.iter().filter(|(n, _)| n.starts_with("F3:blend(")).count(), 4, "{named:?}");
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnFace", "distance": 4, "operation": "join", "name": "Boss"}));
    // An end wall (the face at x = 0) takes a sketch too.
    let wall = run(&mut s, "sketch.create", json!({"plane": {"face": [0.0, -1.0, 15.0]}, "name": "OnWall"}));
    assert_eq!(wall["attachment"], "exact_face", "{wall}");
    run(&mut s, "sketch.finish", json!({}));

    let slab = |s: &Session| {
        let body = s.model.state().body("Slab").unwrap().body.clone();
        let measured = solidcraft_kernel::measure(&body).unwrap();
        (measured.volume, measured.bbox.min.y)
    };
    let (volume, min_y) = slab(&s);
    let boss = std::f64::consts::PI * 9.0 * 4.0;
    // The join of the cylinder is a hair under the analytic sum (about 0.02 mm³ here).
    assert!((volume - (2400.0 + boss)).abs() < 0.05, "slab 40×30×2 plus the boss {}: got {volume}", 2400.0 + boss);
    assert!((min_y - (-6.0)).abs() < 1e-6, "the boss stands 4 mm off y = -2: {min_y}");
    assert_eq!(error(&s, "OnFace"), None);
    assert_eq!(error(&s, "Boss"), None);
    assert_eq!(warning(&s, "Boss"), None);

    change(&mut s, "thick", "4 mm");
    assert_eq!(error(&s, "OnFace"), None);
    assert_eq!(error(&s, "Boss"), None);
    assert_eq!(warning(&s, "OnFace"), None);
    assert_eq!(warning(&s, "Boss"), None);
    let (volume, min_y) = slab(&s);
    assert!((volume - (4800.0 + boss)).abs() < 0.05, "the slab grew with the thickness and the boss stayed whole {}: got {volume}", 4800.0 + boss);
    assert!((min_y - (-8.0)).abs() < 1e-6, "the boss followed the face to y = -4: {min_y}");

    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    cold.refresh();
    let (volume, min_y) = slab(&cold);
    assert!((volume - (4800.0 + boss)).abs() < 0.05 && (min_y - (-8.0)).abs() < 1e-6, "reopened: {volume} {min_y}");
    assert_eq!(error(&cold, "Boss"), None);
}

/// A symmetric Thicken's two skins each keep a name of their own (#16784). Both lie half the
/// thickness from the sheet, so its history gave both the same origin and neither could take
/// an attachment ("this face can't keep an attachment"). Each takes a sketch now, through a
/// later Join too, and the sketch follows its skin when the thickness changes.
#[test]
fn both_skins_of_a_symmetric_thicken_take_a_sketch() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "thick", "expression": "2 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": ["l1"], "distance": 30, "body_name": "Sheet"}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": "thick", "symmetric": true, "body_name": "Slab"}));
    let named = names(&s, "Slab");
    assert!(named.iter().all(|(_, exact)| *exact), "every face of the wall is named exactly: {named:?}");
    let distinct: std::collections::BTreeSet<&String> = named.iter().map(|(n, _)| n).collect();
    assert_eq!(distinct.len(), named.len(), "no two faces share a name: {named:?}");
    for (y, name) in [(1.0, "Front"), (-1.0, "Back")] {
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": [30.0, y, 10.0]}, "name": name}));
        assert_eq!(made["attachment"], "exact_face", "{name}: {made}");
        run(&mut s, "sketch.finish", json!({}));
    }
    // A block joined onto the wall, as in the report: the skins keep their names through it.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 30, "corner": [-10, -5, 0], "body_name": "Tab"}));
    run(&mut s, "solid.combine", json!({"target": "Slab", "tools": ["Tab"], "operation": "join", "name": "Join"}));
    for (y, name) in [(1.0, "AfterFront"), (-1.0, "AfterBack")] {
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": [30.0, y, 10.0]}, "name": name}));
        assert_eq!(made["attachment"], "exact_face", "{name}: {made}");
        run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
    }
    change(&mut s, "thick", "4 mm");
    for name in ["Front", "Back", "Join", "AfterFront", "AfterBack"] {
        assert_eq!(error(&s, name), None, "{name}");
        assert_eq!(warning(&s, name), None, "{name}");
    }
}

/// #37227: the feature on which a solid's faces lose their exact history says so, and only that
/// one: a cube split by a bar and a flat sheet together, and the issue's extrude To Next beside a
/// moved component. Each says it exactly when no face of the result has its history any more, so
/// a case that is taught to keep it stays right here.
#[test]
fn a_feature_that_loses_a_solids_face_history_says_so_on_itself() {
    let check = |s: &mut Session, body: &str, feature: &str| {
        let lost = names(s, body).iter().all(|(_, exact)| !exact);
        let said = warning(s, feature);
        let told = said.as_deref().is_some_and(|w| w.contains(&format!("can't tell where the faces of {body} came from")));
        assert_eq!(told, lost, "{feature}: {said:?} {:?}", names(s, body));
        run(s, "solid.box", json!({"corner": [-1, -1, -1], "length": 2, "width": 2, "height": 2, "operation": "cut", "name": "Later"}));
        assert_eq!(warning(s, "Later"), None, "{feature}: nothing was lost after it");
    };
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    let bar = json!({"corner": [7, 7, -5], "length": 6, "width": 6, "height": 30, "operation": "new", "body_name": "Bar"});
    run(&mut s, "solid.box", bar);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Half"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 25]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Half", "curves": line["created"]["curves"], "distance": 30, "body_name": "Sheet"}));
    for (tool, point, other) in [("Sheet", [10, 1, 10], "Bar"), ("Bar", [7, 8, 10], "Sheet")] {
        let tool = json!({"body": tool, "point": point});
        run(&mut s, "solid.split_body", json!({"body": "Cube", "tool": tool, "tool_sheet": "body", "tool_bodies": [other], "name": "Split"}));
        check(&mut s, "Cube", "Split");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
    }
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
    run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "height": 60, "diameter": 6, "body_name": "Rod"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Other", "translate": [0, 50, 0]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [30, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    let boss = json!({"sketch": "S", "direction": "negative", "operation": "join", "to_next": true, "name": "Boss"});
    run(&mut s, "solid.extrude", boss);
    check(&mut s, "Base", "Boss");
}

/// A fillet replaces the edge between two faces with a face of its own, named after that edge: the
/// two no longer touch. A reference saved while the edge was still there names one of them by the
/// other (`F2:side:l1#[F2:top]`), and the blend is what tells them apart now, so the reference
/// still finds its face and the feature on it still works (#4325).
#[test]
fn a_reference_told_apart_by_a_face_a_blend_replaced_still_finds_its_face() {
    let mut s = crate::session();
    block(&mut s);
    let block = id(&s, "Block");
    // Round the block's top front edge: the front side meets the top only through the blend.
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "Round"}));
    let round = id(&s, "Round");
    let blend = format!("F{round}:blend(F{block}:side:l1|F{block}:top)");
    assert!(names(&s, "Body1").iter().any(|(n, exact)| n == &blend && *exact), "{:?}", names(&s, "Body1"));
    // The front side, pushed out 2 mm while its name still says the top told it apart.
    run(&mut s, "solid.offset_face", json!({"faces": [[20, 0, 5]], "distance": 2, "name": "Push"}));
    let push = id(&s, "Push");
    assert_eq!(s.doc.feature(push).unwrap().face_names, vec![format!("F{block}:side:l1")]);
    let stored = format!("F{block}:side:l1#[F{block}:top]");
    s.doc_mut().feature_mut(push).unwrap().face_names = vec![stored.clone()];
    s.refresh();
    assert_eq!(reselect(&s, "Push").as_deref(), None, "{:?}", error(&s, "Push"));
    assert_eq!(warning(&s, "Push"), None, "found exactly, through the blend");
    // The wall stands 2 mm further out, and the round is still on the corner.
    assert!(solid_at(&s, [20.0, -1.0, 5.0]), "the front side moved out");
    let bounds = s.model.state().body("Body1").unwrap().mesh().bounds();
    assert!((bounds.min.y + 2.0).abs() < 1e-6, "{}", bounds.min.y);
    assert!(names(&s, "Body1").iter().any(|(n, _)| n.contains(":blend(")), "{:?}", names(&s, "Body1"));
    // A qualifier the blend does not separate from the wall still asks for the face again.
    let other = format!("F{block}:side:l1#[F{block}:side:l3]");
    s.doc_mut().feature_mut(push).unwrap().face_names = vec![other.clone()];
    s.refresh();
    assert_eq!(reselect(&s, "Push"), Some(other), "{:?}", error(&s, "Push"));
}

/// Create Sketch on a rim that a join left flush with a boss attaches exactly, and follows the rim
/// when an upstream dimension changes (#4325).
#[test]
fn a_sketch_attaches_to_a_rim_a_join_left_flush_with_a_boss() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "height", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": "height", "body_name": "Body1"}));
    run(&mut s, "solid.shell", json!({"faces": [[20, 10, 20]], "thickness": 1}));
    // Rounding the floor keeps the body off the exact prism route the join would otherwise take.
    run(&mut s, "solid.fillet", json!({"edges": [[20, 1, 1]], "radius": 2}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 19, "base": [10, 10, 1], "operation": "new", "body_name": "Boss"}));
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Boss"], "operation": "join"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [0.5, 10, 20]}, "name": "Rim"}));
    assert_eq!(sketch["attachment"], "exact_face");
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Rim", "distance": 5, "operation": "join", "name": "Peg"}));
    let top = |s: &Session| s.model.state().bodies.iter().map(|b| b.mesh().bounds().max.z).fold(f64::MIN, f64::max);
    assert!((top(&s) - 25.0).abs() < 1e-6, "{}", top(&s));
    // The rim is 10 mm higher: the sketch goes with it, and so does the peg.
    change(&mut s, "height", "30 mm");
    assert_eq!(error(&s, "Peg"), None);
    assert!((top(&s) - 35.0).abs() < 1e-6, "{}", top(&s));
}

/// Two pieces of the same face that both answer to a stored name are not guessed between: the
/// feature asks for the face again, as it does for any name that finds several faces (#4325).
#[test]
fn two_pieces_that_both_answer_to_a_stored_name_are_not_guessed_between() {
    let mut s = crate::session();
    block(&mut s);
    let block = id(&s, "Block");
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 2, "name": "Round"}));
    // A slot through the front wall, top to bottom: the wall is two pieces, and each keeps the
    // round's face along its own top edge.
    run(&mut s, "solid.box", json!({"length": 10, "width": 12, "height": 12, "corner": [15, -1, 0], "body_name": "Slot"}));
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Slot"], "operation": "cut", "name": "SlotCut"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[5, 0, 4]], "distance": 2, "name": "Push"}));
    let push = id(&s, "Push");
    let stored = format!("F{block}:side:l1#[F{block}:top]");
    s.doc_mut().feature_mut(push).unwrap().face_names = vec![stored.clone()];
    s.refresh();
    // Both pieces answer the same name: the feature asks for the face again rather than pick one.
    assert_eq!(reselect(&s, "Push"), Some(stored), "{:?}", error(&s, "Push"));
    // Without the slot the wall is one piece again and the same name finds it, so the refusal
    // above was the second piece answering, not a name that finds nothing.
    run(&mut s, "timeline.suppress", json!({"feature": "SlotCut", "suppressed": true}));
    assert_eq!(error(&s, "Push"), None, "{:?}", error(&s, "Push"));
    assert!(solid_at(&s, [20.0, -1.0, 5.0]), "the front side moved out");
}

/// A sketch on a face of a cut with two sides keeps its attachment (#12124).
#[test]
fn a_sketch_on_a_face_of_a_two_sided_cut_keeps_its_attachment() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, -10], "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    // Two sides on the same side of the sketch plane: the direction fixes the two sides and
    // the sign of a distance turns over only its own side, so a negative first distance and a
    // positive second one put both ends of the cut's tool below the plane; both caps claimed
    // one name and neither face could be told from the other.
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": -7, "distance2": 3, "operation": "cut", "name": "Pocket"}));
    // A sketch on either of the two faces the cut left keeps its attachment.
    for (name, point) in [("OnUpper", [20.0, 15.0, -3.0]), ("OnLower", [20.0, 15.0, -7.0])] {
        let made = s.execute("sketch.create", &json!({"plane": {"face": point}, "name": name}));
        let refused = made.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.is_empty(), "the sketch on the cut's face at {point:?} was refused: {refused}");
        assert_eq!(error(&s, name), None);
    }
    // The two faces have a name each, so the history can tell them apart.
    let cut = id(&s, "Pocket");
    let named = names(&s, "Body1");
    assert!(named.iter().all(|(_, exact)| *exact), "{named:?}");
    assert!(named.iter().any(|(n, _)| n == &format!("F{cut}:bottom")), "{named:?}");
    assert!(named.iter().any(|(n, _)| n == &format!("F{cut}:top")), "{named:?}");
    // The attachment is kept when the design is opened again.
    let cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(error(&cold, "OnUpper"), None);
    assert_eq!(error(&cold, "OnLower"), None);
}

/// A sketch and an offset plane on the end face of a turned part keep their attachment after a
/// modelled Thread on its side (#18460): the thread's cut keeps its history, so the end face it
/// never touched keeps its exact name, and no groove face named from geometry takes that name.
#[test]
fn a_sketch_and_a_plane_on_the_end_face_of_a_threaded_revolve_keep_their_attachment() {
    let mut s = crate::session();
    // The XZ sketch's vertical runs along -Z: a round bar of radius 4 from z = -20 to z = 0.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "y", "angle": "360 deg", "body_name": "Part"}));
    run(&mut s, "solid.thread", json!({"face": [4, 0, -10], "designation": "M8", "length": 10, "from": [4, 0, -20], "modeled": true}));
    for (name, attach) in [
        ("OnEnd", ("sketch.create", json!({"plane": {"face": [1, 0, 0]}, "name": "OnEnd"}))),
        ("Above", ("construct.plane.offset", json!({"base": {"face": [1, 0, 0]}, "offset": 5, "name": "Above"}))),
    ] {
        let refused = s.execute(attach.0, &attach.1).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.is_empty(), "{name} on the end face was refused: {refused}");
        if attach.0 == "sketch.create" {
            run(&mut s, "sketch.finish", json!({}));
        }
        assert_eq!(error(&s, name), None);
    }
}

/// A 100 x 30 x 10 plate ("Block") with a wall on it at x 40 to 50, its left side leaning from x 40
/// at the plate's top to x 44 at z 30, and a post at x 70 to 90 up to z 16. The first extrude's
/// start is the side at y 0.
fn wall_and_post(s: &mut Session) {
    let solids = [
        ("Plate", "new", json!([[0, 0], [100, 0], [100, 10], [0, 10]])),
        ("Wall", "join", json!([[40, 10], [50, 10], [50, 30], [44, 30]])),
        ("Post", "join", json!([[70, 10], [90, 10], [90, 16], [70, 16]])),
    ];
    for (name, operation, points) in solids {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(s, "sketch.line", json!({"points": points, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"distance": 30, "operation": operation, "name": name, "body_name": "Block"}));
    }
}

/// An extrude To Object keeps the history of the body it joins (#43436), and its end, on the To
/// face's surface, has the name of the extrude's cap there. A 10 x 8 lug runs from x 20 To the wall's leaning side, under
/// its whole profile; at z the side is at x = 40 + (z - 10) / 5, so the lug is 21.2 long on average
/// (1696). Its end lies on the wall and disappears in the join, but the end of a copy, mirrored about x 60
/// or patterned 40 along x, stands in the post, which takes 10.8 x 10 x 4 of it (432). Stopped 3
/// short of the side the lug's own end stays: 3 * 1.04^0.5 less along x. Each time the plate's side
/// at y 0, a face of the first extrude, takes an attached sketch and the print face, and so does an end.
#[test]
fn an_extrude_to_object_keeps_the_face_history_of_the_body_its_end_stays_on() {
    let short = 3.0 * 1.04_f64.sqrt();
    let base = 30_000.0 + 8.0 * 20.0 * 30.0 + 20.0 * 6.0 * 30.0;
    let lug = |short: f64| (21.2 - short) * 80.0;
    let copy = |short: f64| lug(short) - (10.8 - short) * 40.0;
    let mirror = ("solid.mirror", json!({"features": ["Lug"], "plane": {"origin": [60, 0, 0], "normal": [1, 0, 0]}}));
    let pattern = ("solid.pattern.rectangular", json!({"features": ["Lug"], "dir1": [1, 0, 0], "spacing1": 40, "count1": 2}));
    // A point on an end, over the post at z 18: the mirrored side is at x = 80 - (z - 10) / 5.
    let (mirrored, patterned, stopped) = ([78.4, -15.0, 18.0], [81.6, -15.0, 18.0], [41.6 - short, -15.0, 18.0]);
    let cases = [
        ("mirrored", json!({}), Some(mirror.clone()), 25, 1, mirrored, base + lug(0.0) + copy(0.0)),
        ("patterned", json!({}), Some(pattern), 25, 1, patterned, base + lug(0.0) + copy(0.0)),
        ("extended, mirrored", json!({"extend_to_face": true}), Some(mirror.clone()), 25, 1, mirrored, base + lug(0.0) + copy(0.0)),
        ("3 short", json!({"to_offset": -3}), None, 20, 1, stopped, base + lug(short)),
        ("3 short, mirrored", json!({"to_offset": -3}), Some(mirror), 26, 2, stopped, base + lug(short) + copy(short)),
    ];
    for (case, extent, copies, faces, ends, on_end, volume) in cases {
        let mut s = crate::session();
        wall_and_post(&mut s);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": [[-20, 12], [-10, 12], [-10, 20], [-20, 20]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"to": [42, -25, 20], "operation": "join", "name": "Lug"});
        params.as_object_mut().unwrap().extend(extent.as_object().unwrap().clone());
        run(&mut s, "solid.extrude", params);
        if let Some((command, params)) = copies {
            run(&mut s, command, params);
        }
        let measured = volume_of(&s, "Block");
        assert!((measured - volume).abs() < 1e-6, "{case}: {measured}, want {volume}");
        let named = names(&s, "Block");
        assert_eq!(named.len(), faces, "{case}: {named:?}");
        assert!(named.iter().all(|(_, exact)| *exact), "{case}: {named:?}");
        let lug = id(&s, "Lug");
        assert_eq!(named.iter().filter(|(name, _)| name.starts_with(&format!("F{lug}:top"))).count(), ends, "{case}: {named:?}");
        for face in [[30.0, 0.0, 5.0], on_end] {
            let made = run(&mut s, "sketch.create", json!({"plane": {"face": face}}));
            assert_eq!(made["attachment"], "exact_face", "{case}, {face:?}: {made}");
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "body.print_face", json!({"body": "Block", "point": face}));
        }
    }
}

/// Beside a second side the end on the To face has the name of the cap at that end, not one by its
/// height, which the other end can have too (#43436): a 10 x 10 profile starts at z 20 and runs down To
/// a ramp and 10 up, straight and tapered. Both ends lie above the sketch, and each has a name of its
/// own, so a sketch on the upper one keeps its attachment, as it did before the lower one had a name.
#[test]
fn both_ends_of_a_two_sided_extrude_to_object_have_a_name_of_their_own() {
    for taper in ["0 deg", "2 deg"] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": [[-20, 5], [40, 5], [40, 18], [-20, 12]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 40, "operation": "new", "body_name": "Ramp"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        let sides =
            json!({"start_offset": 20, "to": [5, 5, 14.5], "distance2": 10, "taper": taper, "operation": "new", "name": "Two", "body_name": "Two"});
        run(&mut s, "solid.extrude", sides);
        let two = id(&s, "Two");
        let named = names(&s, "Two");
        for end in ["top", "bottom"] {
            assert!(named.contains(&(format!("F{two}:{end}"), true)), "{taper}, {end}: {named:?}");
        }
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 30]}}));
        assert_eq!(made["attachment"], "exact_face", "{taper}: {made}");
        run(&mut s, "sketch.finish", json!({}));
    }
}

/// Designs the SolidCraft 0.76.0 release saved while the body lost its history (#43436): the lug of
/// [`an_extrude_to_object_keeps_the_face_history_of_the_body_its_end_stays_on`], mirrored in one and
/// stopped 3 short in the other, with a round of 1 on a lug edge ("Round") and a lug end pushed out by
/// 2 ("Push"). They hold names that release gave from geometry, such as `F9:face:19|F9:face:22`, so their
/// extrude goes on naming the faces so: both find the same edge and face when the plate is made 31
/// deep and all is built again. The volumes are those 0.76.0 measures after that edit, and derived here.
#[test]
fn picks_on_an_extrude_to_object_saved_by_0_76_0_stay_where_they_were() {
    let slant = 1.04_f64.sqrt();
    let base = 31_000.0 + 8.0 * 20.0 * 30.0 + 20.0 * 6.0 * 30.0;
    // What a round of 1 takes off a square edge, by its length, and by how fast that length changes
    // with the depth under the top: the corner's area, and that area's moment about the top.
    let corner = 1.0 - std::f64::consts::FRAC_PI_4;
    let moment = 0.5 - (std::f64::consts::FRAC_PI_4 - 1.0 / 3.0);
    // The copy, from the leaning end at x 78 at its top to x 102.
    let mirrored = base + 1696.0 + (1696.0 - 432.0) + 160.0 - (24.0 * corner - moment / 5.0);
    // The lug, from x 20 to its leaning end, 3 back from the wall and 2 out again.
    let stopped = base + (21.2 - slant) * 80.0 - ((22.0 - slant) * corner - moment / 5.0);
    for (file, volume) in [("to-object-mirrored-round-0.76.0.sc", mirrored), ("to-object-offset-round-0.76.0.sc", stopped)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = crate::session();
        run(&mut s, "doc.open", json!({"path": path}));
        run(&mut s, "timeline.edit", json!({"feature": 2, "set": {"extent.distance": "31"}}));
        for feature in ["Round", "Push"] {
            assert_eq!(error(&s, feature), None, "{file}: {feature}");
        }
        let measured = volume_of(&s, "Block");
        assert!((measured - volume).abs() < 1e-5, "{file}: {measured}, want {volume}");
    }
}

/// The lug of such a design (feature 8) keeps naming its faces so through an edit that leaves it To Object. Made a
/// distance and then To Object again it is as a new one: the body has its history.
#[test]
fn an_extrude_to_object_saved_by_0_76_0_has_its_history_once_it_is_picked_anew() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/to-object-mirrored-round-0.76.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path}));
    for later in ["Push", "Round"] {
        run(&mut s, "timeline.delete", json!({"feature": later}));
    }
    let exact = |s: &Session| names(s, "Block").iter().filter(|(_, exact)| *exact).count();
    run(&mut s, "timeline.edit", json!({"feature": 8, "set": {"extent.to": [42.4, -25, 22]}}));
    assert_eq!((exact(&s), names(&s, "Block").len()), (0, 25), "{:?}", names(&s, "Block"));
    run(&mut s, "timeline.edit", json!({"feature": 8, "set": {"extent.to": null, "extent.distance": "20"}}));
    run(&mut s, "timeline.edit", json!({"feature": 8, "set": {"extent.to": [42, -25, 20]}}));
    assert_eq!((exact(&s), names(&s, "Block").len()), (25, 25), "{:?}", names(&s, "Block"));
}

/// A whole-turn revolve cut drawn in the plane a revolved body has its seam in turns its tool's
/// seam away from that plane (#18039). Its faces keep the names of the profile lines that made
/// them: the turn's own history says nothing of the profile, and read as the revolve's it named
/// every face of the groove after the axis line, so a reference to one found none of them.
#[test]
fn a_whole_turn_revolve_cut_turned_off_the_seam_names_its_faces_after_their_profile_lines() {
    let mut s = crate::session();
    for (sketch, points) in [("A", [[10, 0], [30, 0], [30, 20], [10, 20]]), ("B", [[25, 5], [35, 5], [35, 15], [25, 15]])] {
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": sketch}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[0, -5], [0, 25]]}));
        run(&mut s, "sketch.finish", json!({}));
        let (name, operation) = if sketch == "A" { ("Ring", "new") } else { ("Groove", "cut") };
        let axis = json!({"type": "sketch_line", "curve": "l5"});
        let mut p = json!({"sketch": sketch, "profiles": [0], "axis": axis, "angle": "360 deg", "operation": operation, "name": name});
        if sketch == "A" {
            p["body_name"] = json!("Body1");
        }
        run(&mut s, "solid.revolve", p);
        assert_eq!(error(&s, name), None);
    }
    let groove = id(&s, "Groove");
    let named = names(&s, "Body1");
    // The groove's floor (l4, at x = 25) and its two walls (l1 and l3); l2 lies outside the ring.
    for line in ["l1", "l3", "l4"] {
        let face = format!("F{groove}:side:{line}");
        assert!(named.iter().any(|(n, exact)| *exact && (n == &face || n.starts_with(&format!("{face}#")))), "{face}: {named:?}");
    }
    assert!(named.iter().all(|(n, _)| !n.starts_with(&format!("F{groove}:side:l5"))), "named after the axis: {named:?}");
}

/// The faces of a modelled thread's groove are named by their index, which moves when the
/// thread's length changes. No exact name leans on one (#18460): a feature on a face beside the
/// groove finds that same face after the change, or fails asking for it again, never another.
#[test]
fn a_reference_beside_a_thread_s_groove_never_moves_to_another_face_when_the_thread_grows() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [4, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "y", "angle": "360 deg", "body_name": "Part"}));
    let thread = json!({"face": [4, 0, -10], "designation": "M8", "length": 10, "from": [4, 0, -20], "modeled": true, "name": "Thread"});
    run(&mut s, "solid.thread", thread);
    let no_exact_index = |s: &mut Session, when: &str| {
        let faces = listed(s, "Part");
        assert!(faces.iter().all(|(n, exact, _)| !*exact || !n.contains(":face:")), "{when}: {faces:?}");
    };
    no_exact_index(&mut s, "threaded");
    // Planes on both end faces: the threaded end, which the groove runs into, and the other.
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [1, 0, -20]}, "offset": 5, "name": "Below"}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [1, 0, 0]}, "offset": 5, "name": "Above"}));
    let stored = |s: &Session, name: &str| s.doc.find_feature(name).map(|f| f.face_names.clone()).unwrap_or_default();
    let before = [stored(&s, "Below"), stored(&s, "Above")];
    assert!(before.iter().flatten().all(|n| !n.contains(":face:")), "{before:?}");
    run(&mut s, "timeline.edit", json!({"feature": "Thread", "set": {"length": "14"}}));
    no_exact_index(&mut s, "grown");
    for ((name, z), names) in [("Below", -20.0), ("Above", 0.0)].into_iter().zip(before) {
        if error(&s, name).is_some() {
            assert!(reselect(&s, name).is_some(), "{name} failed without asking for its face: {:?}", error(&s, name));
            continue;
        }
        // Found: the stored name still names the end face it was made on.
        let faces = listed(&mut s, "Part");
        for n in &names {
            let on: Vec<f64> = faces.iter().filter(|(f, _, _)| f == n).map(|(_, _, c)| c[2]).collect();
            assert!(on.len() == 1 && (on[0] - z).abs() < 1e-3, "{name}: {n} is now at {on:?} in {faces:?}");
        }
    }
}

#[test]
fn a_sketch_attaches_to_a_chamfer_that_takes_the_whole_side_wall() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 85.5, "width": 85.5, "height": 11, "corner": [0, 0, 0], "body_name": "B"}));
    let bottom = [[42.75, 0., 0.], [42.75, 85.5, 0.], [0., 42.75, 0.], [85.5, 42.75, 0.]];
    run(&mut s, "solid.chamfer", json!({"edges": bottom, "distance": "11", "distance2": "1.75"}));
    assert!(names(&s, "B").iter().all(|(_, exact)| *exact), "{:?}", names(&s, "B"));
    run(&mut s, "sketch.create", json!({"plane": {"face": [84.6745, 79.3562, 5.8114]}}));
}

/// The issue's design (#21293): a revolved part, two revolve cuts, and a sketch projecting two
/// edges of the second cut's groove.
fn revolve_with_two_cuts_projected() -> (Session, u64) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 100], [6, 100]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [6, 100], "through": [20, 65], "end": [25, 30]}));
    run(&mut s, "sketch.line", json!({"points": [[25, 30], [25, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "Z", "angle": "360 deg"}));
    for groove in [[[26, -20], [23, -22], [26, -24]], [[22, -80], [12, -85], [22, -90]]] {
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        run(&mut s, "sketch.line", json!({"points": groove, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": "Z", "angle": "360 deg", "operation": "cut"}));
    }
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "30"}));
    let profile = run(&mut s, "sketch.create", json!({"plane": "Plane1", "name": "Projection"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [9.585, 9.585, 84.222]}, {"edge": [-9.585, -9.585, 84.222]}]}));
    run(&mut s, "sketch.finish", json!({}));
    (s, profile)
}

#[test]
fn saved_projections_of_a_revolve_cuts_flanks_open_with_0_45_numbered_names() {
    let (s, profile) = revolve_with_two_cuts_projected();
    let (first, cut) = (id(&s, "Revolve1"), id(&s, "Revolve3"));
    let state = s.model.state();
    let expected = &state.sketch(profile).unwrap().sketch;
    assert_eq!(expected.links.len(), 2);
    assert!(expected.links.iter().all(|link| !link.lost));
    // 0.45.0 named both flanks of the second cut's groove after its first line, numbered, and
    // the face they cut without the other cut's flank (#21293). Synthetic saved links of that form.
    let old = |n: u32, tie: u32| format!("F{first}:side:a1#[F{first}:side:l3]|F{cut}:side:l1#{n}~{tie}");
    for names in [None, Some([old(1, 2), old(2, 1)]), Some([old(2, 2), old(1, 1)])] {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        if let Some(names) = &names {
            let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
            for (link, name) in sketch.links.iter_mut().zip(names) {
                link.edge_name = Some(name.clone());
            }
        }
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection"), None, "{names:?}");
        let reopened = cold.model.state();
        let actual = &reopened.sketch(profile).unwrap().sketch;
        assert!(actual.links.iter().all(|link| !link.lost), "{names:?}");
        assert_eq!(actual.curves, expected.curves, "{names:?}");
        assert_eq!(actual.points, expected.points, "{names:?}");
    }
    // A point off the edge and a name whose other face is numbered too find nothing.
    let near = Vec3::new(9.585, 9.585, 84.222);
    for (name, at) in [(old(1, 2), near + Vec3::new(0., 0., 3.)), (format!("F{first}:side:a1#2#[F{first}:side:l3]|F{cut}:side:l1#1~2"), near)] {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        sketch.links[0].edge_name = Some(name.clone());
        sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Body1".into(), at };
        let cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        assert!(error(&cold, "Projection").is_some(), "{name} at {at:?}");
    }
}

/// A plate with a slot through it, and a block joined on it whose one side stands in line with the
/// slot's: the top edge of that side, rounded, was saved by 0.30.1 as the edge of the slot's
/// opposite wall (#14782). It is still found, at the middle of the edge only, and only where the
/// saved name's other face is there and the opposite wall is.
#[test]
fn a_rounded_edge_saved_with_the_wall_across_a_cut_is_found_at_its_point() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate", "body_name": "Part"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [20, 9]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": -10, "operation": "cut", "name": "Slot"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 9], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join", "name": "Block"}));
    let edge = Vec3::new(15., 9., 15.);
    run(&mut s, "solid.fillet", json!({"edges": [[edge.x, edge.y, edge.z]], "radius": 2, "name": "Round"}));
    let (slot, block, round) = (id(&s, "Slot"), id(&s, "Block"), id(&s, "Round"));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let rounded = saved["features"].as_array().unwrap().iter().position(|f| f["id"].as_u64() == Some(round)).unwrap();
    let now = saved["features"][rounded]["edge_names"][0].as_str().unwrap().to_owned();
    let wall = now.split('|').find(|face| face.starts_with(&format!("F{slot}:side:"))).unwrap_or_else(|| panic!("the slot's wall names it: {now}"));
    let across: Vec<String> = names(&s, "Part")
        .into_iter()
        .map(|(name, _)| name.split('#').next().unwrap().to_owned())
        .filter(|name| name.starts_with(&format!("F{slot}:side:")) && name != wall.split('#').next().unwrap())
        .collect();
    let volume = volume_of(&s, "Part");
    let open = |name: String, at: Vec3| {
        let mut saved = saved.clone();
        saved["features"][rounded]["edge_names"] = json!([name]);
        saved["features"][rounded]["edges"] = json!([[at.x, at.y, at.z]]);
        saved["features"][rounded]["edge_refs"] = json!([]);
        crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap())
    };
    assert!(across.len() >= 3, "{across:?}");
    for other in &across {
        let name = |face: &str| format!("{face}|{other}#[F1:bottom]");
        let found = open(name(&format!("F{block}:top")), edge);
        assert_eq!(error(&found, "Round"), None, "{other}");
        assert!((volume_of(&found, "Part") - volume).abs() < 1e-9, "{other}");
        // Off the middle of the edge, or beside another face, the edge stays lost.
        assert!(error(&open(name(&format!("F{block}:top")), edge + Vec3::new(2., 0., 0.)), "Round").is_some(), "{other}");
        assert!(error(&open(name("F1:top"), edge), "Round").is_some(), "{other}");
    }
    // A wall the slot never had is a curve taken out since.
    assert!(error(&open(format!("F{block}:top|F{slot}:side:l99#[F1:bottom]"), edge), "Round").is_some());
}

/// A 40 x 30 x 20 block ("Block") with a blind hole ("Hole", 16 deep from the bottom) whose wall
/// breaks out through the block's y = 30 side, and a slot ("Slot", z 8 to 12) across the hole that
/// cuts its wall in pieces. A sketch ("Projection") projects the four lines where the hole's
/// wall meets that side, each between the side and a piece of the wall.
fn hole_wall_in_pieces_projected() -> (Session, u64, [Vec3; 4]) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 29], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 16, "operation": "cut", "name": "Hole"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -5], "p1": [30, 35]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 4, "start_offset": 8, "operation": "cut", "name": "Slot"}));
    // The hole's wall meets the y = 30 side where x = 20 ± √(3² - 1²).
    let dx = 8f64.sqrt();
    let at = [Vec3::new(20.0 - dx, 30.0, 4.0), Vec3::new(20.0 + dx, 30.0, 4.0), Vec3::new(20.0 - dx, 30.0, 14.0), Vec3::new(20.0 + dx, 30.0, 14.0)];
    let profile = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Projection"}))["sketch"].as_u64().unwrap();
    let refs: Vec<Value> = at.iter().map(|p| json!({"edge": [p.x, p.y, p.z]})).collect();
    run(&mut s, "sketch.project", json!({"refs": refs}));
    run(&mut s, "sketch.finish", json!({}));
    (s, profile, at)
}

#[test]
fn saved_projections_of_numbered_edges_open_after_the_face_they_bound_is_split_into_named_pieces() {
    let (s, profile, at) = hole_wall_in_pieces_projected();
    let state = s.model.state();
    let expected = &state.sketch(profile).unwrap().sketch;
    assert_eq!(expected.links.len(), 4);
    assert!(expected.links.iter().all(|link| !link.lost));
    // Today the hole's wall is in pieces, each named after the faces around it, and each line
    // lies between the side and a piece.
    let names: Vec<String> = expected.links.iter().map(|link| link.edge_name.clone().unwrap_or_default()).collect();
    assert!(names.iter().all(|n| n.contains(":side:c1#[")), "{names:?}");
    // 0.46.2 saved such a wall as one face, and the lines between it and the side as numbered
    // edges between those two faces (#22928): synthetic saved links of that form, in two orders.
    let whole = |n: &str, k: usize| format!("{}~{k}", n.split_once("#[").unwrap().0);
    let old: Vec<String> = names.iter().enumerate().map(|(i, n)| whole(n, i + 1)).collect();
    let reversed: Vec<String> = names.iter().enumerate().map(|(i, n)| whole(n, names.len() - i)).collect();
    assert!(old.iter().all(|n| !n.contains('#')), "{old:?}");
    for saved in [names.clone(), old.clone(), reversed] {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        for (link, name) in sketch.links.iter_mut().zip(&saved) {
            link.edge_name = Some(name.clone());
        }
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection"), None, "{saved:?}");
        let reopened = cold.model.state();
        let actual = &reopened.sketch(profile).unwrap().sketch;
        assert!(actual.links.iter().all(|link| !link.lost), "{saved:?}");
        assert_eq!(actual.curves, expected.curves, "{saved:?}");
        assert_eq!(actual.points, expected.points, "{saved:?}");
    }
    // A point off every such edge (on the side, 3 mm from the wall) still finds nothing.
    let mut doc = solidcraft_doc::Document::clone(&s.doc);
    let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
    sketch.links[0].edge_name = Some(old[0].clone());
    sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Body1".into(), at: at[0] - Vec3::new(3.0, 0.0, 0.0) };
    let cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    assert!(error(&cold, "Projection").is_some(), "{} off the edge", old[0]);
}

/// The volume of body `name` (0 when there is none).
fn volume_of(s: &Session, name: &str) -> f64 {
    s.model.state().body(name).map_or(0.0, |b| solidcraft_kernel::measure(&b.body).unwrap().volume)
}

/// A 100 x 20 x 20 bar ("Bar") notched at the top of its +x end ("Notch") and sawn in two at
/// x 88 to 90 ("Saw"); the long piece renamed "Main" and slotted ("Slot", which names it).
fn sawn_bar(s: &mut Session) {
    run(s, "solid.box", json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "Bar"}));
    run(s, "solid.box", json!({"length": 5, "width": 40, "height": 10, "corner": [95, -10, 10], "operation": "cut", "name": "Notch"}));
    run(s, "solid.box", json!({"length": 2, "width": 40, "height": 40, "corner": [88, -10, -10], "operation": "cut", "name": "Saw"}));
    // A saw saved before #29302, which names its pieces by their faces alone (a cut made since
    // gives the bar's name to the long piece).
    if let Some(saw) = s.doc_mut().features.iter_mut().find(|f| f.name == "Saw") {
        saw.name_kept_by = None;
    }
    s.refresh();
    // The end piece (x 90 to 100) keeps the bar's name, the long piece (x 0 to 88) is the saw's.
    assert_eq!(body_at(s, [95.0, 10.0, 5.0]).as_deref(), Some("Bar"));
    assert_eq!(body_at(s, [50.0, 10.0, 5.0]).as_deref(), Some("Bar (1)"));
    run(s, "body.rename", json!({"body": "Bar (1)", "name": "Main"}));
    let stored = s.doc.features.iter().find(|f| f.name == "Saw").map(|f| f.body_names.clone()).unwrap_or_default();
    assert_eq!(stored, ["Main"], "the saw stores its piece's name");
    run(
        s,
        "solid.box",
        json!({"length": 10, "width": 40, "height": 5, "corner": [40, -10, 15], "operation": "cut", "targets": ["Main"], "name": "Slot"}),
    );
}

/// Whether body `name` has volume `want` (mm³).
fn has_volume(s: &Session, name: &str, want: f64) -> bool {
    (volume_of(s, name) - want).abs() < 1e-6 * want
}

/// #21552: the pieces a cut saws a body into take their names first by the faces the cut made
/// on them, so a renamed piece keeps its name when an upstream edit takes away the face that
/// held a piece's least face name. Edited to take the whole end of the bar, the notch took the
/// end piece's `+x` face: the long piece's least name then sorted first, it took the bar's name
/// and the end piece took `Main`, so the slot cut into `Main` silently missed it.
#[test]
fn a_renamed_piece_of_a_sawn_bar_keeps_its_name_when_an_upstream_notch_takes_the_end() {
    let mut s = crate::session();
    sawn_bar(&mut s);
    assert!(has_volume(&s, "Main", 88.0 * 400.0 - 1000.0), "{}", volume_of(&s, "Main"));
    assert!(has_volume(&s, "Bar", 4000.0 - 1000.0), "{}", volume_of(&s, "Bar"));
    // The notch now takes the whole end: the end piece is x 90 to 95.
    run(&mut s, "timeline.edit", json!({"feature": "Notch", "set": {"height": "20", "corner": [95, -10, 0]}}));
    for feature in ["Notch", "Saw", "Slot"] {
        assert_eq!(error(&s, feature), None, "{feature}");
    }
    assert_eq!(body_at(&s, [50.0, 10.0, 5.0]).as_deref(), Some("Main"));
    assert_eq!(body_at(&s, [92.0, 10.0, 5.0]).as_deref(), Some("Bar"));
    assert!(!solid_at(&s, [45.0, 10.0, 17.5]), "the slot still cuts the long piece");
    assert!(has_volume(&s, "Main", 88.0 * 400.0 - 1000.0), "{}", volume_of(&s, "Main"));
    assert!(has_volume(&s, "Bar", 2000.0), "{}", volume_of(&s, "Bar"));
    // Evaluated again from its features alone, as on opening it, the design names them so too.
    let mut again = solidcraft_doc::Model::new();
    again.no_cache = true;
    again.evaluate(&s.doc);
    let state = again.state();
    let starts_at = |name: &str, x: f64| state.body(name).is_some_and(|b| (b.mesh().bounds().min.x - x).abs() < 1e-9);
    assert!(starts_at("Main", 0.0) && starts_at("Bar", 90.0), "{:?}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    // And back: the notch at the top of the end again leaves every name where it was.
    run(&mut s, "timeline.edit", json!({"feature": "Notch", "set": {"height": "10", "corner": [95, -10, 10]}}));
    assert_eq!(body_at(&s, [50.0, 10.0, 5.0]).as_deref(), Some("Main"));
    assert_eq!(body_at(&s, [95.0, 10.0, 5.0]).as_deref(), Some("Bar"));
    assert!(has_volume(&s, "Main", 88.0 * 400.0 - 1000.0), "{}", volume_of(&s, "Main"));
}

/// A design saved before #21552 keeps naming the pieces its features split bodies into by their
/// least face name alone, which the body names it stores mean: it opens with every piece under
/// the name it was saved with, and its features say so.
#[test]
fn a_design_saved_before_pieces_followed_their_cut_faces_opens_with_its_names() {
    let mut s = crate::session();
    sawn_bar(&mut s);
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(file["features"].as_array().unwrap().iter().all(|f| f.get("least_face_piece_order").is_none()));
    file["format"] = json!("solidcraft/67");
    file.as_object_mut().unwrap().remove("format_pending");
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| f.least_face_piece_order));
    assert_eq!(body_at(&reopened, [50.0, 10.0, 5.0]).as_deref(), Some("Main"));
    assert_eq!(body_at(&reopened, [95.0, 10.0, 5.0]).as_deref(), Some("Bar"));
    assert!(has_volume(&reopened, "Main", 88.0 * 400.0 - 1000.0), "{}", volume_of(&reopened, "Main"));
    assert_eq!(error(&reopened, "Slot"), None);
}

/// #14785: a sphere's face was `F1:face:0` before it had a role, and a round of its rim, with the
/// pieces a later cut leaves of it, was named after that. Edges saved by such names are found.
#[test]
fn edges_beside_a_round_named_after_a_sphere_s_old_name_reopen() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 15, "center": [0, 0, 0], "name": "Ball"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 40, "base": [0, 0, -20], "axis": "Z", "operation": "cut", "name": "Bore"}));
    let height = 209f64.sqrt();
    run(&mut s, "solid.chamfer", json!({"edges": [[4, 0, height]], "distance": 1, "name": "Mouth"}));
    let (ball, bore, mouth) = (id(&s, "Ball"), id(&s, "Bore"), id(&s, "Mouth"));
    let edges = run(&mut s, "model.edges", json!({"body": "Body1"}));
    // The rims of the chamfer, two halves on the ball and two in the bore.
    let rims: Vec<(String, Value)> = edges["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"].as_str().unwrap().matches(":blend(").count() == 1)
        .map(|e| (e["name"].as_str().unwrap().to_owned(), e["mid"].clone()))
        .collect();
    assert_eq!(rims.len(), 4, "{rims:?}");
    run(&mut s, "solid.fillet", json!({"edges": rims.iter().map(|(_, at)| at.clone()).collect::<Vec<_>>(), "radius": 0.2, "name": "Soft"}));
    let volume = volume_of(&s, "Body1");
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let soft = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Soft").unwrap();
    // As 0.40.0 wrote them.
    let chamfer = format!("F{mouth}:blend(F{ball}:side|F{bore}:side");
    let old: Vec<String> = rims
        .iter()
        .map(|(name, _)| {
            assert!(name.contains(&chamfer), "{name}");
            let old = name.replace(&chamfer, &format!("F{mouth}:blend:F{ball}:face:0|F{bore}:side"));
            old.replace(&format!("F{ball}:side"), &format!("F{ball}:face:0")).replace(')', "")
        })
        .collect();
    soft["edge_names"] = json!(old);
    soft["edge_refs"] = json!([]);
    let cold = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(error(&cold, "Soft"), None);
    assert!(has_volume(&cold, "Body1", volume));
    // Another feature's number is no name of the ball's face.
    let soft = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Soft").unwrap();
    soft["edge_names"] = json!(old.iter().map(|name| name.replace(":face:0", ":face:1")).collect::<Vec<_>>());
    let lost = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert!(reselect(&lost, "Soft").is_some());
}

/// The issue's plate (#29302): a 20 x 20 x 2 plate ("Plate") with 2 x 2 x 6 posts joined at z 1
/// (`posts`: their corners), cut through the posts by a slab at z 2.5 to 3 ("Slab").
fn slabbed_plate(s: &mut Session, posts: &[[f64; 3]]) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 2, "body_name": "Plate", "name": "Plate"}));
    for (k, corner) in posts.iter().enumerate() {
        let name = format!("Post{}", k + 1);
        run(s, "solid.box", json!({"corner": corner, "length": 2, "width": 2, "height": 6, "operation": "join", "targets": ["Plate"], "name": name}));
    }
    run(
        s,
        "solid.box",
        json!({"corner": [-5, -5, 2.5], "length": 30, "width": 30, "height": 0.5, "operation": "cut", "targets": ["Plate"], "name": "Slab"}),
    );
}

/// The volume of body `name` in `model`'s last state (0 when there is none).
fn model_volume(model: &solidcraft_doc::Model, name: &str) -> f64 {
    model.state().body(name).map_or(0.0, |b| solidcraft_kernel::measure(&b.body).unwrap().volume)
}

/// #29302: once a cut gave a body's name to its largest piece, the name stays on that piece. The
/// post made 300 tall, its top (2 x 2 x (301 - 3) = 1,192 mm³) is now larger than the plate's
/// piece (800 + 2 x 2 x 0.5 = 802 mm³), which keeps `Plate`: evaluated again from the features
/// alone and reopened, too. Choosing by size each time, or by the faces, would name the top.
#[test]
fn the_piece_a_cut_gave_the_name_keeps_it_when_an_upstream_edit_makes_another_larger() {
    let mut s = crate::session();
    slabbed_plate(&mut s, &[[9.0, 9.0, 1.0]]);
    assert!(has_volume(&s, "Plate", 802.0) && has_volume(&s, "Plate (1)", 16.0), "{} {}", volume_of(&s, "Plate"), volume_of(&s, "Plate (1)"));
    run(&mut s, "timeline.edit", json!({"feature": "Post1", "set": {"height": "300"}}));
    assert!(has_volume(&s, "Plate", 802.0), "{}", volume_of(&s, "Plate"));
    assert!(has_volume(&s, "Plate (1)", 1192.0), "{}", volume_of(&s, "Plate (1)"));
    let mut again = solidcraft_doc::Model::new();
    again.no_cache = true;
    again.evaluate(&s.doc);
    assert!((model_volume(&again, "Plate") - 802.0).abs() < 1e-6, "{}", model_volume(&again, "Plate"));
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(has_volume(&reopened, "Plate", 802.0), "{}", volume_of(&reopened, "Plate"));
}

/// #29302: a cut saved before then has no record, and names the pieces by their faces as before:
/// the post's top (16 mm³) keeps `Plate`, and the plate's piece (802 mm³) is `Plate (1)`. Opening
/// it and renaming a body stores no record in it.
#[test]
fn a_cut_saved_before_the_largest_piece_kept_the_name_opens_with_its_names() {
    let mut s = crate::session();
    slabbed_plate(&mut s, &[[9.0, 9.0, 1.0]]);
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for f in file["features"].as_array_mut().unwrap() {
        // The post's join saves the field too (#37253): it can keep touching pieces apart.
        assert_eq!(f.get("name_kept_by").is_some(), matches!(f["name"].as_str(), Some("Slab" | "Post1")), "{f}");
        f.as_object_mut().unwrap().remove("name_kept_by");
    }
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    assert!(has_volume(&reopened, "Plate", 16.0), "{}", volume_of(&reopened, "Plate"));
    assert!(has_volume(&reopened, "Plate (1)", 802.0), "{}", volume_of(&reopened, "Plate (1)"));
    run(&mut reopened, "body.rename", json!({"body": "Plate (1)", "name": "Base"}));
    assert!(has_volume(&reopened, "Base", 802.0), "{}", volume_of(&reopened, "Base"));
    let slab = reopened.doc.features.iter().find(|f| f.name == "Slab").unwrap();
    assert_eq!(slab.name_kept_by, None);
}

/// #29302: the record holds the least name of the faces the cut made on the piece, with the faces
/// that tell apart the pieces of that face (`#[...]`), then (#43524) the least face of the plate
/// only that piece holds (`F1:+x`). Through two posts, the plate's piece holds
/// two pieces of the slab's underside, told apart by their posts. With the first post lowered
/// into the plate, one is left and its name loses them: the plate's piece keeps the name by the
/// face it is a piece of. By the faces alone the post's top would take it (`+z` sorts before `-z`).
#[test]
fn the_piece_a_cut_gave_the_name_keeps_it_when_its_cut_face_is_named_anew() {
    let mut s = crate::session();
    slabbed_plate(&mut s, &[[4.0, 4.0, 1.0], [14.0, 14.0, 1.0]]);
    // 800 + 2 x (2 x 2 x 0.5) = 804 mm³ and the two tops.
    assert!(has_volume(&s, "Plate", 804.0), "{}", volume_of(&s, "Plate"));
    let slab = s.doc.features.iter().find(|f| f.name == "Slab").unwrap();
    let (slab, record) = (slab.id, slab.name_kept_by.clone().unwrap_or_default());
    let [(_, key), (_, end)] = record.as_slice() else { panic!("{record:?}") };
    assert!(key.contains("#[") && end == "F1:+x", "{key} {end}");
    run(&mut s, "timeline.edit", json!({"feature": "Post1", "set": {"height": "1"}}));
    let now = s.model.state().name_kept_by(slab).unwrap_or_default().to_vec();
    assert!(now.len() == 2 && !now[0].1.contains("#[") && solidcraft_doc::naming::strip_piece(key) == now[0].1, "{key} {now:?}");
    assert!(has_volume(&s, "Plate", 802.0), "{}", volume_of(&s, "Plate"));
    assert!(has_volume(&s, "Plate (1)", 16.0), "{}", volume_of(&s, "Plate (1)"));
}

/// #29302: a cut's record holds the key of the one body it first split, and only that body is
/// matched against it. The slab splits one plate (`Plate`, two posts, so its key has a `#[...]`)
/// and records its piece. A second
/// plate (`Other`) is split by the same slab only once its post is raised, after the record was
/// stored: its pieces are of the same slab face as the first plate's, so the recorded key's stem
/// is on one of them too, but the record says nothing of `Other`. It names its pieces by their
/// faces, as the cut did before the record: the post's top (16 mm³) keeps `Other`.
#[test]
fn a_cut_names_the_pieces_of_a_body_it_split_later_by_their_faces_not_by_another_bodys_record() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 2, "body_name": "Plate", "name": "Plate"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [4, 4, 1], "length": 2, "width": 2, "height": 6, "operation": "join", "targets": ["Plate"], "name": "Post1"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [14, 14, 1], "length": 2, "width": 2, "height": 6, "operation": "join", "targets": ["Plate"], "name": "Post3"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [40, 0, 0], "length": 20, "width": 20, "height": 2, "operation": "new", "body_name": "Other", "name": "Other"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [44, 4, 1], "length": 2, "width": 2, "height": 1.2, "operation": "join", "targets": ["Other"], "name": "Post2"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-5, -5, 2.5], "length": 70, "width": 30, "height": 0.5, "operation": "cut", "targets": ["Plate", "Other"], "name": "Slab"}),
    );
    let slab = s.doc.features.iter().find(|f| f.name == "Slab").unwrap();
    let (slab, record) = (slab.id, slab.name_kept_by.clone().unwrap_or_default());
    let [(_, key), _] = record.as_slice() else { panic!("{record:?}") };
    assert!(key.contains("#["), "{key}");
    assert!(has_volume(&s, "Plate", 804.0), "{}", volume_of(&s, "Plate"));
    assert!(has_volume(&s, "Other", 800.0 + 4.0 * 0.2), "{}", volume_of(&s, "Other"));
    // The second plate's post now reaches through the slab.
    run(&mut s, "timeline.edit", json!({"feature": "Post2", "set": {"height": "6"}}));
    let now = s.model.state().name_kept_by(slab).unwrap_or_default().to_vec();
    assert_eq!(now, record.as_slice(), "the record of the cut is the first plate's alone: {key} {now:?}");
    let faces = |name: &str| -> Vec<String> { solidcraft_doc::naming::face_names(s.model.state().body(name).unwrap()).iter().cloned().collect() };
    let stem = solidcraft_doc::naming::strip_piece(key);
    let on_other: Vec<String> =
        ["Other", "Other (1)"].iter().flat_map(|n| faces(n)).filter(|f| solidcraft_doc::naming::strip_piece(f) == stem).collect();
    assert!(!on_other.is_empty(), "the record's stem {stem} is on the second plate's pieces: {key} {on_other:?}");
    assert!(has_volume(&s, "Plate", 804.0), "{}", volume_of(&s, "Plate"));
    assert!(has_volume(&s, "Other", 16.0), "{}", volume_of(&s, "Other"));
    assert!(has_volume(&s, "Other (1)", 802.0), "{}", volume_of(&s, "Other (1)"));
}

/// #29302: a cut that first splits two bodies keeps the face order for good, as cuts did before:
/// box `A` (x -10 to 4) and box `B` (x -4 to 10) cut at x 0 to 1. Each keeps its name on the piece
/// whose cut face sorts first (`+x`, the right one): `A` on its 3 x 10 x 10 = 300 mm³ offcut, `B` on
/// its 900 mm³ part. The record is dropped, and the names stay after an upstream edit, evaluated
/// again without the cache and reopened.
#[test]
fn a_cut_that_first_splits_two_bodies_keeps_the_face_order() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-10, 0, 0], "length": 14, "width": 10, "height": 10, "body_name": "A", "name": "A"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-4, 0, 0], "length": 14, "width": 10, "height": 10, "operation": "new", "body_name": "B", "name": "B"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, -5, -5], "length": 1, "width": 20, "height": 20, "operation": "cut", "targets": ["A", "B"], "name": "Slab"}),
    );
    assert!(has_volume(&s, "A", 300.0) && has_volume(&s, "B", 900.0), "{} {}", volume_of(&s, "A"), volume_of(&s, "B"));
    assert_eq!(s.doc.features.iter().find(|f| f.name == "Slab").map(|f| f.name_kept_by.clone()), Some(None));
    // `A` made 12 tall: 3 x 10 x 12 = 360 mm³.
    run(&mut s, "timeline.edit", json!({"feature": "A", "set": {"height": "12"}}));
    assert!(has_volume(&s, "A", 360.0) && has_volume(&s, "B", 900.0), "{} {}", volume_of(&s, "A"), volume_of(&s, "B"));
    let mut again = solidcraft_doc::Model::new();
    again.no_cache = true;
    again.evaluate(&s.doc);
    assert!((model_volume(&again, "A") - 360.0).abs() < 1e-6, "{}", model_volume(&again, "A"));
    assert!((model_volume(&again, "B") - 900.0).abs() < 1e-6, "{}", model_volume(&again, "B"));
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(has_volume(&reopened, "A", 360.0) && has_volume(&reopened, "B", 900.0), "{} {}", volume_of(&reopened, "A"), volume_of(&reopened, "B"));
}

/// #29302: two bodies one feature made, cut alike, keep the face order. A first cut (`Slab1`, z 5
/// to 6) takes the tops off a plate's two posts, so `Plate (1)` and `Plate (2)` are both its
/// bodies; a second cut (`Slab2`, z 17 to 18) splits each top into a 6 x 10 x 11 = 660 mm³ piece
/// and a 6 x 10 x 2 = 120 mm³ one. It first splits two bodies, so both tops keep their names on
/// the piece whose cut face sorts first (the 120 mm³ one, `+z` before `-z`) and the record is
/// dropped. The names stay put when the second post is made too short to reach the cut and then
/// tall again (only the first top split in between), after an upstream edit, evaluated again
/// without the cache and reopened.
#[test]
fn bodies_a_cut_first_splits_together_keep_the_face_order() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 10, "height": 2, "body_name": "Plate", "name": "Plate"}));
    for (k, x) in [2, 22].into_iter().enumerate() {
        let name = format!("Post{}", k + 1);
        run(
            &mut s,
            "solid.box",
            json!({"corner": [x, 0, 1], "length": 6, "width": 10, "height": 19, "operation": "join", "targets": ["Plate"], "name": name}),
        );
    }
    for (name, z) in [("Slab1", 5), ("Slab2", 17)] {
        let targets = if name == "Slab1" { json!(["Plate"]) } else { json!(["Plate (1)", "Plate (2)"]) };
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-5, -5, z], "length": 40, "width": 20, "height": 1, "operation": "cut", "targets": targets, "name": name}),
        );
    }
    let tops = |s: &Session| [volume_of(s, "Plate (1)"), volume_of(s, "Plate (2)")];
    // 30 x 10 x 2 + 2 x (6 x 10 x 3) = 960 mm³.
    assert!(has_volume(&s, "Plate", 960.0), "{}", volume_of(&s, "Plate"));
    assert!(has_volume(&s, "Plate (1)", 120.0) && has_volume(&s, "Plate (2)", 120.0), "{:?}", tops(&s));
    assert_eq!(s.doc.features.iter().find(|f| f.name == "Slab2").map(|f| f.name_kept_by.clone()), Some(None));
    // The names on the two tops' upper pieces (x 5 and x 25).
    let (first, second) = (body_at(&s, [5.0, 5.0, 19.0]), body_at(&s, [25.0, 5.0, 19.0]));
    assert!(first.is_some() && second.is_some() && first != second, "{first:?} {second:?}");
    // The second post ends below the cut (z 16): only the first top is split, and keeps its name
    // on the same piece; the second top (6 x 10 x 10 = 600 mm³) keeps its own.
    run(&mut s, "timeline.edit", json!({"feature": "Post2", "set": {"height": "15"}}));
    assert_eq!(body_at(&s, [5.0, 5.0, 19.0]), first, "{:?}", tops(&s));
    assert_eq!(body_at(&s, [25.0, 5.0, 10.0]), second, "{:?}", tops(&s));
    run(&mut s, "timeline.edit", json!({"feature": "Post2", "set": {"height": "19"}}));
    assert_eq!((body_at(&s, [5.0, 5.0, 19.0]), body_at(&s, [25.0, 5.0, 19.0])), (first, second), "{:?}", tops(&s));
    assert!(has_volume(&s, "Plate (1)", 120.0) && has_volume(&s, "Plate (2)", 120.0), "{:?}", tops(&s));
    // The plate made 3 thick: 900 + 2 x (6 x 10 x 2) = 1,140 mm³; both cuts are evaluated again.
    run(&mut s, "timeline.edit", json!({"feature": "Plate", "set": {"height": "3"}}));
    assert!(has_volume(&s, "Plate", 1140.0), "{}", volume_of(&s, "Plate"));
    assert!(has_volume(&s, "Plate (1)", 120.0) && has_volume(&s, "Plate (2)", 120.0), "{:?}", tops(&s));
    let mut again = solidcraft_doc::Model::new();
    again.no_cache = true;
    again.evaluate(&s.doc);
    for name in ["Plate (1)", "Plate (2)"] {
        assert!((model_volume(&again, name) - 120.0).abs() < 1e-6, "{name}: {}", model_volume(&again, name));
    }
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(has_volume(&reopened, "Plate (1)", 120.0) && has_volume(&reopened, "Plate (2)", 120.0), "{:?}", tops(&reopened));
}

/// #29302: a cut that first splits one of several bodies one feature made keeps the face order.
/// The plate, posts and cuts as above, but the second post ends at z 16 when `Slab2` is added, so
/// it splits only the first top. That top's sibling, the second top, is `Slab1`'s too, and a later
/// split of it would carry the same keys: the record is dropped. Every name stays on its piece as
/// the second post is made tall enough to be split (its name on the face order's piece) and short
/// again.
#[test]
fn a_cut_that_first_splits_one_of_a_features_bodies_keeps_the_face_order() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 10, "height": 2, "body_name": "Plate", "name": "Plate"}));
    for (k, (x, height)) in [(2, 19), (22, 15)].into_iter().enumerate() {
        let name = format!("Post{}", k + 1);
        run(
            &mut s,
            "solid.box",
            json!({"corner": [x, 0, 1], "length": 6, "width": 10, "height": height, "operation": "join", "targets": ["Plate"], "name": name}),
        );
    }
    for (name, z) in [("Slab1", 5), ("Slab2", 17)] {
        let targets = if name == "Slab1" { json!(["Plate"]) } else { json!(["Plate (1)", "Plate (2)"]) };
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-5, -5, z], "length": 40, "width": 20, "height": 1, "operation": "cut", "targets": targets, "name": name}),
        );
    }
    assert_eq!(s.doc.features.iter().find(|f| f.name == "Slab2").map(|f| f.name_kept_by.clone()), Some(None));
    // The first top's upper (6 x 10 x 2 = 120 mm³) and lower (660 mm³) pieces, and the second top.
    let names = |s: &Session| [body_at(s, [5.0, 5.0, 19.0]), body_at(s, [5.0, 5.0, 10.0]), body_at(s, [25.0, 5.0, 10.0])];
    let at_15 = names(&s);
    assert!(at_15.iter().all(Option::is_some), "{at_15:?}");
    assert!(has_volume(&s, at_15[0].as_deref().unwrap_or_default(), 120.0), "{at_15:?}");
    run(&mut s, "timeline.edit", json!({"feature": "Post2", "set": {"height": "19"}}));
    assert_eq!(names(&s)[..2], at_15[..2]);
    assert_eq!(body_at(&s, [25.0, 5.0, 19.0]), at_15[2], "the second top's name on its piece in the face order");
    run(&mut s, "timeline.edit", json!({"feature": "Post2", "set": {"height": "15"}}));
    assert_eq!(names(&s), at_15);
}

/// #29302: a design saved rolled back to before a cut whose record is still empty, with a body
/// past the marker whose name was never pinned, stores the cut's piece as it opens, with the names
/// it pins from the whole timeline: the plate's piece (802 mm³).
#[test]
fn a_design_opened_rolled_back_stores_the_piece_a_cut_past_the_marker_gave_the_name() {
    let mut s = crate::session();
    slabbed_plate(&mut s, &[[9.0, 9.0, 1.0]]);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [40, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "Extra", "name": "Extra"}),
    );
    let record = s.doc.features.iter().find(|f| f.name == "Slab").and_then(|f| f.name_kept_by.clone());
    assert_eq!(record.as_ref().map(Vec::len), Some(2), "{record:?}");
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = file["features"].as_array_mut().unwrap();
    let at = features.iter().position(|f| f["name"] == "Slab").unwrap();
    for f in features.iter_mut() {
        if f["name"] == "Slab" {
            f["name_kept_by"] = json!([]);
        }
        if f["name"] == "Extra" {
            f["body_names"] = json!([]);
        }
    }
    file["marker"] = json!(at);
    let reopened = crate::session_opened_at(solidcraft_doc::Document::from_json(&file.to_string()).unwrap(), None, None);
    let slab = reopened.doc.features.iter().find(|f| f.name == "Slab").unwrap();
    assert_eq!(slab.name_kept_by, record);
}

/// #43524: a 100 x 20 x 20 bar cut through by the outline of sketch `S` (`draw`, a command and its
/// parameters, on plane XY) as `Cut`, and `Body1`, the piece that kept the bar's name, lifted 50 by
/// `Mv`.
fn cut_bar_lifted(s: &mut Session, draw: &[(&str, Value)]) {
    run(s, "solid.box", json!({"length": 100, "width": 20, "height": 20, "corner": [0, 0, 0], "name": "Bar"}));
    run(s, "sketch.create", json!({"name": "S", "plane": "XY"}));
    for (command, params) in draw {
        run(s, command, params.clone());
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "S", "distance": 20, "operation": "cut", "name": "Cut"}));
    run(s, "solid.move", json!({"bodies": ["Body1"], "translate": [0, 0, 50], "name": "Mv"}));
}

/// The cut's outline of [`cut_bar_lifted`] drawn anew: `curves` deleted from sketch `S`, then `draw`.
fn draw_cut_anew(s: &mut Session, curves: &[&str], draw: (&str, Value)) {
    run(s, "sketch.edit", json!({"sketch": "S"}));
    run(s, "sketch.delete", json!({"entities": curves}));
    run(s, draw.0, draw.1);
    run(s, "sketch.finish", json!({}));
}

/// The rectangle across the bar of [`cut_bar_lifted`] from x `at` to `at` + 5.
fn across(at: f64) -> (&'static str, Value) {
    ("sketch.rectangle.two_point", json!({"p0": [at, -5], "p1": [at + 5.0, 25]}))
}

/// Body `name`'s x min, x max and z min (its mesh's bounds), if there is such a body.
fn x_span(s: &Session, name: &str) -> Option<[f64; 3]> {
    s.model.state().body(name).map(|b| {
        let bounds = b.mesh().bounds();
        [bounds.min.x, bounds.max.x, bounds.min.z]
    })
}

/// Whether `Body1` spans `kept` and `Body1 (1)` spans `rest` (x min, x max, z min).
fn pieces_at(s: &Session, kept: [f64; 3], rest: [f64; 3]) -> bool {
    let near = |got: Option<[f64; 3]>, want: [f64; 3]| got.is_some_and(|got| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6));
    near(x_span(s, "Body1"), kept) && near(x_span(s, "Body1 (1)"), rest)
}

/// What cut `Cut` saves of the piece that kept the bar's name: the face names.
fn kept_by_cut(s: &Session) -> Vec<String> {
    s.doc.find_feature("Cut").and_then(|f| f.name_kept_by.clone()).unwrap_or_default().into_iter().map(|(_, face)| face).collect()
}

/// #43524, the issue's bar: the piece a cut gave the bar's name keeps it when the cut's outline is
/// deleted and drawn anew, and the Move on it stays with it. Cut at x 60 to 65, the left piece
/// (60 x 20 x 20 = 24,000 mm³, the right 35 x 400 = 14,000) is `Body1`, lifted to z 50; drawn anew at
/// x 30 to 35, it is x 0 to 30, still lifted, and `Body1 (1)` is x 35 to 100 on the floor. The other
/// way, cut at 30 to 35, the right piece (65 x 400 = 26,000 mm³, the left 12,000) is lifted; drawn
/// anew at 60 to 65, it is x 65 to 100. The new lines name the cut's walls after them (`l5` to `l8`),
/// so no piece has the wall the cut saved (`F3:side:l4`, `F3:side:l2`), and the face order gave the
/// name to the right piece both times; the end of the bar that only that piece holds tells it. Undo
/// and Redo, evaluating again from the features alone, and reopening keep it.
#[test]
fn the_piece_a_cut_gave_the_name_keeps_it_when_the_cuts_outline_is_drawn_anew() {
    for (from, to) in [(60.0, 30.0), (30.0, 60.0)] {
        let mut s = crate::session();
        cut_bar_lifted(&mut s, &[across(from)]);
        let left = from > 50.0;
        let kept = |at: f64| if left { [0.0, at, 50.0] } else { [at + 5.0, 100.0, 50.0] };
        let rest = |at: f64| if left { [at + 5.0, 100.0, 0.0] } else { [0.0, at, 0.0] };
        assert!(pieces_at(&s, kept(from), rest(from)), "cut at {from}: {:?} {:?}", x_span(&s, "Body1"), x_span(&s, "Body1 (1)"));
        draw_cut_anew(&mut s, &["l1", "l2", "l3", "l4"], across(to));
        assert_eq!(error(&s, "Cut"), None);
        assert!(pieces_at(&s, kept(to), rest(to)), "cut at {from}, then {to}: {:?} {:?}", x_span(&s, "Body1"), x_span(&s, "Body1 (1)"));
        // The wall the cut made on the piece (the rectangle's left or right line), then the bar's end.
        let saved = if left { ["F3:side:l4", "F1:-x"] } else { ["F3:side:l2", "F1:+x"] };
        assert_eq!(kept_by_cut(&s), saved);
        run(&mut s, "edit.undo", json!({}));
        assert!(pieces_at(&s, kept(from), rest(from)), "undone, {from}: {:?}", x_span(&s, "Body1"));
        run(&mut s, "edit.redo", json!({}));
        assert!(pieces_at(&s, kept(to), rest(to)), "redone, {to}: {:?}", x_span(&s, "Body1"));
        let mut again = solidcraft_doc::Model::new();
        again.no_cache = true;
        again.evaluate(&s.doc);
        let lifted = again.state().body("Body1").map(|b| [b.mesh().bounds().min.x, b.mesh().bounds().min.z]);
        assert!(lifted.is_some_and(|[x, z]| (x - kept(to)[0]).abs() < 1e-6 && (z - 50.0).abs() < 1e-6), "evaluated again: {lifted:?}");
        let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(pieces_at(&reopened, kept(to), rest(to)), "reopened: {:?}", x_span(&reopened, "Body1"));
    }
}

/// #43524: a cut's outline drawn anew where the bar's name is on one of three pieces, or a circle,
/// keeps the name on its piece. Rectangles at x 50 to 55 and 80 to 85 leave x 0 to 50 (20,000 mm³),
/// 55 to 80 (10,000) and 85 to 100 (6,000): the first is `Body1`. Its rectangle drawn anew at 30 to 35
/// (`l9` to `l12`), it is x 0 to 30; the face order gave the name to the middle piece (`F3:side:l10`
/// sorts first). A circle of radius 12 about (30, 10), wider than the bar, leaves the right piece the
/// larger (x 30 to 100 less half the circle in the bar, the left x 0 to 30 less the other half);
/// drawn anew about (60, 10), the right piece is x 60 + √(12² - 10²) to 100 and stays `Body1`, where
/// the face order gave the name to the left piece. Rectangles at 10 to 15 and 80 to 85 leave the middle
/// piece the largest (65 x 400 = 26,000 mm³): it holds no face of the bar the others do not, so the
/// cut saves only its wall (`F3:side:l2`, the first rectangle's right line), and keeps the name on
/// it when the other rectangle is drawn anew.
#[test]
fn the_piece_a_cut_gave_the_name_keeps_it_when_one_of_its_outlines_or_a_circle_is_drawn_anew() {
    let mut s = crate::session();
    cut_bar_lifted(&mut s, &[across(50.0), across(80.0)]);
    let lifted = |s: &Session, x: f64| body_at(s, [x, 10.0, 60.0]);
    assert_eq!(lifted(&s, 25.0).as_deref(), Some("Body1"));
    draw_cut_anew(&mut s, &["l1", "l2", "l3", "l4"], across(30.0));
    assert_eq!(error(&s, "Cut"), None);
    assert_eq!(lifted(&s, 15.0).as_deref(), Some("Body1"), "three pieces");
    assert!(body_at(&s, [50.0, 10.0, 10.0]).is_some_and(|b| b != "Body1") && x_span(&s, "Body1").is_some_and(|x| (x[1] - 30.0).abs() < 1e-6));

    let mut s = crate::session();
    cut_bar_lifted(&mut s, &[("sketch.circle.center", json!({"center": [30, 10], "radius": 12}))]);
    assert_eq!(lifted(&s, 75.0).as_deref(), Some("Body1"));
    draw_cut_anew(&mut s, &["c1"], ("sketch.circle.center", json!({"center": [60, 10], "radius": 12})));
    assert_eq!(error(&s, "Cut"), None);
    assert_eq!(lifted(&s, 90.0).as_deref(), Some("Body1"), "a circle");
    assert_eq!(body_at(&s, [10.0, 10.0, 10.0]).as_deref(), Some("Body1 (1)"));

    let mut s = crate::session();
    cut_bar_lifted(&mut s, &[across(10.0), across(80.0)]);
    assert_eq!(lifted(&s, 50.0).as_deref(), Some("Body1"));
    assert_eq!(kept_by_cut(&s), ["F3:side:l2"], "the middle piece holds no face of the bar of its own");
    draw_cut_anew(&mut s, &["l5", "l6", "l7", "l8"], across(70.0));
    assert_eq!(lifted(&s, 50.0).as_deref(), Some("Body1"), "the middle piece");
    assert!(x_span(&s, "Body1").is_some_and(|x| (x[0] - 15.0).abs() < 1e-6 && (x[1] - 70.0).abs() < 1e-6), "{:?}", x_span(&s, "Body1"));
}

/// #43524: a design saved with the cut and opened again, its bodies taken from the saved model, which
/// keeps no history of their faces, keeps the name on its piece when the cut's outline is then drawn
/// anew, as the session that made it does: the issue's bar, cut at x 60 to 65, drawn anew at 30 to 35,
/// `Body1` x 0 to 30 and lifted. Saved and opened again after that, it is still.
#[test]
fn a_reopened_cut_keeps_the_name_on_its_piece_when_its_outline_is_drawn_anew() {
    let dir = std::env::temp_dir().join(format!("solidcraft-cut-drawn-anew-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = crate::session();
    cut_bar_lifted(&mut s, &[across(60.0)]);
    run(&mut s, "file.save", json!({"path": dir.join("cut.sc")}));
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": dir.join("cut.sc")}));
    assert!(pieces_at(&opened, [0.0, 60.0, 50.0], [65.0, 100.0, 0.0]), "opened: {:?}", x_span(&opened, "Body1"));
    draw_cut_anew(&mut opened, &["l1", "l2", "l3", "l4"], across(30.0));
    assert!(pieces_at(&opened, [0.0, 30.0, 50.0], [35.0, 100.0, 0.0]), "drawn anew: {:?}", x_span(&opened, "Body1"));
    run(&mut opened, "file.save", json!({"path": dir.join("drawn anew.sc")}));
    let mut again = crate::session();
    run(&mut again, "doc.open", json!({"path": dir.join("drawn anew.sc")}));
    assert!(pieces_at(&again, [0.0, 30.0, 50.0], [35.0, 100.0, 0.0]), "opened again: {:?}", x_span(&again, "Body1"));
    let _ = std::fs::remove_dir_all(dir);
}

/// #43524: `cut-outline-drawn-anew-0.76.0.sc`, saved by the SolidCraft 0.76.0 release, is the issue's
/// bar after its outline was drawn anew at x 30 to 35. 0.76.0 had given `Body1` to the right piece
/// then (x 35 to 100, lifted), and its cut saved only the wall (`F3:side:l4`), which no piece has. It
/// opens as it was saved, its record as it is, also evaluated again from its features alone.
#[test]
fn a_cut_drawn_anew_in_0_76_0_opens_with_the_names_it_was_saved_with() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cut-outline-drawn-anew-0.76.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = ([35.0, 100.0, 50.0], [0.0, 30.0, 0.0]);
    assert!(pieces_at(&opened, saved.0, saved.1), "as saved: {:?} {:?}", x_span(&opened, "Body1"), x_span(&opened, "Body1 (1)"));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(pieces_at(&opened, saved.0, saved.1), "rebuilt: {:?}", x_span(&opened, "Body1"));
    assert_eq!(kept_by_cut(&opened), ["F3:side:l4"]);
    let mut again = solidcraft_doc::Model::new();
    again.no_cache = true;
    again.evaluate(&opened.doc);
    let lifted = again.state().body("Body1").map(|b| [b.mesh().bounds().min.x, b.mesh().bounds().min.z]);
    assert!(lifted.is_some_and(|[x, z]| (x - 35.0).abs() < 1e-6 && (z - 50.0).abs() < 1e-6), "evaluated again: {lifted:?}");
}

/// #21552: a feature mirror that saws a body into pieces also orders its pieces by the faces
/// the mirrored cut made (`F<src>:<role>@F<mirror>.1`), so a renamed piece keeps its name when
/// an upstream edit removes the face holding a piece's least face name.
#[test]
fn a_renamed_piece_of_a_mirrored_cut_keeps_its_name_when_an_upstream_notch_takes_the_end() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 200, "width": 20, "height": 20, "corner": [-100, -10, -10], "operation": "new", "body_name": "Beam"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 40, "height": 10, "corner": [95, -20, 0], "operation": "cut", "name": "Notch"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 40, "height": 40, "corner": [-90, -20, -20], "operation": "cut", "name": "Saw"}));
    run(&mut s, "solid.mirror", json!({"features": ["Saw"], "plane": "YZ", "name": "MirrorSaw"}));
    assert_eq!(body_at(&s, [0.0, 0.0, 0.0]).as_deref(), Some("Beam"));
    assert_eq!(body_at(&s, [-95.0, 0.0, 0.0]).as_deref(), Some("Beam (1)"));
    assert_eq!(body_at(&s, [92.0, 0.0, 5.0]).as_deref(), Some("Beam (2)"));
    run(&mut s, "body.rename", json!({"body": "Beam (2)", "name": "RightEnd"}));
    let stored = s.doc.features.iter().find(|f| f.name == "MirrorSaw").map(|f| f.body_names.clone()).unwrap_or_default();
    assert_eq!(stored, ["RightEnd"], "the mirror stores its piece's name");
    run(
        &mut s,
        "solid.box",
        json!({"length": 2, "width": 40, "height": 5, "corner": [91, -20, -10], "operation": "cut", "targets": ["RightEnd"], "name": "Slot"}),
    );
    assert!(has_volume(&s, "Beam", 176.0 * 400.0), "{}", volume_of(&s, "Beam"));
    assert!(has_volume(&s, "RightEnd", 3000.0 - 200.0), "{}", volume_of(&s, "RightEnd"));
    // The notch now takes the whole +x end, removing the beam's original `+x` face.
    run(&mut s, "timeline.edit", json!({"feature": "Notch", "set": {"height": "20", "corner": [95, -20, -10]}}));
    for feature in ["Notch", "Saw", "MirrorSaw", "Slot"] {
        assert_eq!(error(&s, feature), None, "{feature}");
    }
    assert_eq!(body_at(&s, [0.0, 0.0, 0.0]).as_deref(), Some("Beam"));
    assert_eq!(body_at(&s, [-95.0, 0.0, 0.0]).as_deref(), Some("Beam (1)"));
    assert_eq!(body_at(&s, [92.0, 0.0, 5.0]).as_deref(), Some("RightEnd"));
    assert!(!solid_at(&s, [92.0, 0.0, -7.5]), "the slot still cuts the right end piece");
    assert!(has_volume(&s, "Beam", 176.0 * 400.0), "{}", volume_of(&s, "Beam"));
    assert!(has_volume(&s, "RightEnd", 2000.0 - 200.0), "{}", volume_of(&s, "RightEnd"));
}

/// #4341: suppressing or deleting the feature that created a blend's target body must never jump
/// a Fillet or Chamfer onto another body in the design. Suppressing the upstream maker leaves the
/// blend failing with a clear suppressed-maker diagnostic (nothing re-pointed, distinct from
/// `Reselect`/`unknown body`) and recovers cleanly on unsuppress; deleting the upstream maker
/// invalidates cached state and fails with an actionable missing-reference error.
#[test]
fn suppressing_or_deleting_target_body_never_jumps_blend_to_another_body() {
    let fillet_removed = (4.0 - std::f64::consts::PI) * 30.0;
    let chamfer_removed = 2.0 * 30.0;
    for (command, size, removed) in [("solid.fillet", "radius", fillet_removed), ("solid.chamfer", "distance", chamfer_removed)] {
        for clear_body in [false, true] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 10, "name": "Extrude1", "body_name": "Body1"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S2"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [140, 30]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S2", "distance": 10, "operation": "new", "name": "Extrude2", "body_name": "Body2"}));
            run(&mut s, command, json!({"edges": [[40, 15, 10]], size: 2, "name": "Blend"}));
            if clear_body {
                let bid = id(&s, "Blend");
                match &mut s.doc_mut().feature_mut(bid).unwrap().kind {
                    solidcraft_doc::FeatureKind::Fillet { body, .. } | solidcraft_doc::FeatureKind::Chamfer { body, .. } => *body = None,
                    other => panic!("unexpected feature kind: {other:?}"),
                }
                s.refresh();
            }
            assert_eq!(error(&s, "Blend"), None, "{command} clear_body={clear_body}");
            assert_eq!(warning(&s, "Blend"), None, "{command} clear_body={clear_body}");
            assert!(has_volume(&s, "Body1", 12000.0 - removed), "{command}: {}", volume_of(&s, "Body1"));
            assert!(has_volume(&s, "Body2", 12000.0), "{command}: {}", volume_of(&s, "Body2"));

            // Suppressing Extrude1 leaves Blend failing with a suppressed-maker error (not Reselect)
            // and must never touch Body2.
            run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": true}));
            let suppressed_err = error(&s, "Blend").unwrap_or_default();
            assert!(
                suppressed_err.contains("Extrude1") && suppressed_err.contains("suppressed"),
                "{command} clear_body={clear_body}: {suppressed_err}"
            );
            assert!(reselect(&s, "Blend").is_none(), "{command} clear_body={clear_body}: suppressed maker must not ask to reselect");
            assert!(has_volume(&s, "Body2", 12000.0), "{command} jumped onto Body2: {}", volume_of(&s, "Body2"));
            assert!(solid_at(&s, [139.9, 15.0, 9.9]), "{command} blended Body2's edge");

            // Cold rebuild matches incremental state.
            let mut cold = crate::session_new(solidcraft_doc::Document::clone(&s.doc));
            cold.model.no_cache = true;
            cold.refresh();
            assert_eq!(error(&cold, "Blend"), error(&s, "Blend"), "cold {command}");
            assert!(has_volume(&cold, "Body2", 12000.0), "cold {command}");

            // Unsuppressing Extrude1 restores the exact original blend with no error or warning.
            run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": false}));
            assert_eq!(error(&s, "Blend"), None, "unsuppressed {command}");
            assert_eq!(warning(&s, "Blend"), None, "unsuppressed {command}");
            assert!(has_volume(&s, "Body1", 12000.0 - removed), "unsuppressed {command}: {}", volume_of(&s, "Body1"));
            assert!(has_volume(&s, "Body2", 12000.0), "unsuppressed {command}: {}", volume_of(&s, "Body2"));

            // Transitioning from suppressed -> deleted invalidates any cached state and errors clearly.
            run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": true}));
            assert!(error(&s, "Blend").as_deref().is_some_and(|e| e.contains("suppressed")));
            run(&mut s, "timeline.delete", json!({"features": ["Extrude1"]}));
            let err = error(&s, "Blend").expect("deleted upstream maker must error");
            if clear_body {
                assert!(reselect(&s, "Blend").is_some(), "{command}: expected reselect, got {err}");
            } else {
                assert!(err.contains("unknown body `Body1`"), "{command}: {err}");
            }
            assert!(has_volume(&s, "Body2", 12000.0), "{command} deleted maker jumped onto Body2: {}", volume_of(&s, "Body2"));
        }
    }
}

/// An unnamed single-body fillet saved without edge names, edge refs, or an explicit body keeps
/// following the moved edge via the unique-nearest fallback (with a warning) when the sole box is
/// resized so the pick lies more than 5% off the edge.
#[test]
fn single_body_unnamed_fillet_follows_moved_edge_after_resize_with_warning() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "len", "width": 30, "height": 10, "name": "Box1", "body_name": "Body1"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 2, "name": "Round"}));
    let fid = id(&s, "Round");
    {
        let f = s.doc_mut().feature_mut(fid).unwrap();
        f.edge_names.clear();
        f.edge_refs.clear();
        if let solidcraft_doc::FeatureKind::Fillet { body, .. } = &mut f.kind {
            *body = None;
        }
    }
    s.refresh();
    let strip = (4.0 - std::f64::consts::PI) * 30.0;
    assert_eq!(error(&s, "Round"), None);
    assert_eq!(warning(&s, "Round"), None);
    assert!(has_volume(&s, "Body1", 12000.0 - strip), "{}", volume_of(&s, "Body1"));

    // Resize so the saved pick at x=40 is 6 mm off the moved edge at x=34 (> 5% of the ~46.4 mm
    // body diagonal, so outside pick reach) while remaining uniquely nearest within 0.25 * size.
    change(&mut s, "len", "34 mm");
    assert_eq!(error(&s, "Round"), None);
    let warn = warning(&s, "Round").unwrap_or_default();
    assert!(warn.contains("re-found on the nearest edge"), "{warn}");
    assert!(has_volume(&s, "Body1", 34.0 * 30.0 * 10.0 - strip), "{}", volume_of(&s, "Body1"));
    assert!(!solid_at(&s, [33.9, 15.0, 9.9]), "fillet must land on the moved x=34 top edge");
    assert!(solid_at(&s, [0.1, 15.0, 9.9]), "opposite top edge must stay sharp");
}

/// #4341: an unnamed legacy Fillet or Chamfer (empty `edge_names`, `body: None`) must neither
/// remap its bounding box onto an unrelated body when its original body disappears nor jump onto
/// an unrelated nearby edge on the same body when the picked edge is gone.
#[test]
fn unnamed_blend_never_jumps_to_another_body_or_unrelated_edge() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "len", "width": 30, "height": 10, "name": "Extrude1", "body_name": "Body1"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [100, 0, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "name": "Extrude2", "body_name": "Body2"}),
    );
    run(&mut s, "solid.chamfer", json!({"edges": [[40, 15, 10]], "distance": 2, "name": "Bevel"}));
    let bid = id(&s, "Bevel");
    {
        let f = s.doc_mut().feature_mut(bid).unwrap();
        f.edge_names.clear();
        if let solidcraft_doc::FeatureKind::Chamfer { body, .. } = &mut f.kind {
            *body = None;
        }
    }
    s.refresh();
    assert_eq!(error(&s, "Bevel"), None);
    assert!(has_volume(&s, "Body1", 12000.0 - 60.0));
    assert!(has_volume(&s, "Body2", 12000.0));

    // Suppressing Extrude1 leaves only Body2: EdgeRef must NOT remap onto Body2.
    run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": true}));
    assert!(error(&s, "Bevel").is_some(), "unnamed chamfer with Body1 gone must fail cleanly");
    assert!(has_volume(&s, "Body2", 12000.0), "unnamed chamfer jumped to Body2: {}", volume_of(&s, "Body2"));

    // Restore Extrude1, drop edge_refs, and shrink Body1 so the picked point is 6 mm off the
    // nearest edge (within the old 0.25 * size jump radius): must refuse instead of chamfering x=34.
    run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": false}));
    s.doc_mut().feature_mut(bid).unwrap().edge_refs.clear();
    change(&mut s, "len", "34 mm");
    assert!(error(&s, "Bevel").is_some(), "disappeared edge must fail cleanly instead of jumping");
    assert!(has_volume(&s, "Body1", 34.0 * 30.0 * 10.0), "chamfer jumped to another edge on Body1: {}", volume_of(&s, "Body1"));
    assert!(has_volume(&s, "Body2", 12000.0));
}

/// #4341: suppressing an upstream joined feature on the same body leaves a Fillet/Chamfer on its
/// edges failing with a suppressed-feature diagnostic (leaving the base body untouched and
/// distinct from `Reselect`), recovers cleanly on unsuppress, and transitions to `Reselect` when
/// the maker feature is deleted instead.
#[test]
fn suppressed_vs_deleted_joined_maker_on_same_body_is_distinct_and_recovers() {
    let fillet_removed = (1.0 - std::f64::consts::FRAC_PI_4) * 10.0;
    let chamfer_removed = 0.5 * 10.0;
    for (command, size, removed) in [("solid.fillet", "radius", fillet_removed), ("solid.chamfer", "distance", chamfer_removed)] {
        let mut s = crate::session();
        block(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "BossSketch"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, 10], "p1": [25, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "BossSketch", "distance": 5, "operation": "join", "name": "Boss"}));
        run(&mut s, command, json!({"edges": [[25, 15, 15]], size: 1, "name": "Blend", "tangent_chain": false}));
        assert_eq!(error(&s, "Blend"), None, "{command}");
        assert!(has_volume(&s, "Body1", 12500.0 - removed), "{command}: {}", volume_of(&s, "Body1"));

        // Suppress Boss: Body1 stays at 12000 mm³, Blend fails naming suppressed Boss (not Reselect).
        run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": true}));
        let suppressed_err = error(&s, "Blend").unwrap_or_default();
        assert!(suppressed_err.contains("Boss") && suppressed_err.contains("suppressed"), "{command}: {suppressed_err}");
        assert!(reselect(&s, "Blend").is_none(), "suppressed {command} must not ask to reselect");
        assert!(has_volume(&s, "Body1", 12000.0), "suppressed {command} touched Body1: {}", volume_of(&s, "Body1"));

        // Unsuppress Boss: Blend resolves the original edge again.
        run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": false}));
        assert_eq!(error(&s, "Blend"), None, "unsuppressed {command}");
        assert_eq!(warning(&s, "Blend"), None, "unsuppressed {command}");
        assert!(has_volume(&s, "Body1", 12500.0 - removed), "unsuppressed {command}: {}", volume_of(&s, "Body1"));

        // Suppress then delete Boss: must switch cleanly from suppressed error to Reselect error.
        run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": true}));
        assert!(error(&s, "Blend").as_deref().is_some_and(|e| e.contains("suppressed")));
        run(&mut s, "timeline.delete", json!({"features": ["Boss"]}));
        assert!(reselect(&s, "Blend").is_some(), "deleted {command}: {:?}", error(&s, "Blend"));
        assert!(has_volume(&s, "Body1", 12000.0), "deleted {command} touched Body1: {}", volume_of(&s, "Body1"));
    }
}

/// #4341: a single Fillet spanning two bodies skips the edge whose maker is suppressed (with a
/// warning) while keeping only the surviving body's own edge rounded, never jumping the skipped
/// edge onto the surviving body.
#[test]
fn multi_body_blend_skips_suppressed_body_without_jumping_to_surviving_body() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 10, "name": "Extrude1", "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S2"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100, 0], "p1": [140, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S2", "distance": 10, "operation": "new", "name": "Extrude2", "body_name": "Body2"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10], [140, 15, 10]], "radius": 2, "name": "Both"}));
    let strip = (4.0 - std::f64::consts::PI) * 30.0;
    assert_eq!(error(&s, "Both"), None);
    assert!(has_volume(&s, "Body1", 12000.0 - strip));
    assert!(has_volume(&s, "Body2", 12000.0 - strip));

    run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": true}));
    assert_eq!(error(&s, "Both"), None);
    let warn = warning(&s, "Both").unwrap_or_default();
    assert!(warn.contains("Extrude1") && warn.contains("suppressed"), "{warn}");
    assert!(has_volume(&s, "Body2", 12000.0 - strip), "Body2 must keep only its own rounded edge: {}", volume_of(&s, "Body2"));
    assert!(solid_at(&s, [100.1, 15.0, 9.9]), "Body2's opposite top edge must stay sharp");

    run(&mut s, "timeline.suppress", json!({"feature": "Extrude1", "suppressed": false}));
    assert_eq!(error(&s, "Both"), None);
    assert_eq!(warning(&s, "Both"), None);
    assert!(has_volume(&s, "Body1", 12000.0 - strip));
    assert!(has_volume(&s, "Body2", 12000.0 - strip));
}

/// #26245: a round whose edges an upstream edit removed fails on the first of them it meets, and
/// its editor needs all of them at once. A 100 x 60 x 20 block with a 20 x 20 x 10 lug on its left
/// side, from a sketch of its own; the round takes two edges of the block, the lug's join to it
/// and the lug's far top edge, and a piece of the block's bottom left edge beside the lug. Deleting
/// the lug's rectangle takes its two edges, and `lost_blend_picks` names exactly those, the join
/// too, though its point lies 5 mm from the block's bottom edge, which a pick by point would take
/// instead. The bottom edge's piece is whole again, and still found.
#[test]
fn a_round_lists_every_edge_an_upstream_edit_removed() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-50, -30], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "BaseSketch", "distance": 20, "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "LugSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-70, -10], "p1": [-50, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"name": "Lugs", "sketch": "LugSketch", "distance": 10, "operation": "join"}));
    let edges = json!([[-50, 0, 20], [-50, -10, 5], [-70, 0, 10], [0, -30, 20], [-50, -20, 0]]);
    run(&mut s, "solid.fillet", json!({"name": "Round", "body": "Body1", "radius": 1, "edges": edges}));
    assert_eq!(error(&s, "Round"), None);
    // Looked up as the editor does, on the bodies as they are before the round.
    let lost = |s: &mut Session| {
        let round = s.doc.find_feature("Round").cloned().unwrap();
        run(s, "timeline.roll_to", json!({"feature": "Lugs"}));
        let lost = solidcraft_doc::lost_blend_picks(&s.doc, &s.model.state(), &round).unwrap();
        run(s, "timeline.roll_to", json!({}));
        lost
    };
    assert_eq!(lost(&mut s), Vec::<usize>::new(), "nothing is lost yet");

    run(&mut s, "sketch.edit", json!({"sketch": "LugSketch"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(reselect(&s, "Round").is_some(), "{:?}", error(&s, "Round"));
    assert_eq!(lost(&mut s), vec![1, 2]);

    // Given the picks that are left, the round builds again.
    let kept = json!([[-50, 0, 20], [0, -30, 20], [-50, -20, 0]]);
    let params = json!({"body": "Body1", "radius": 1, "edges": kept});
    run(&mut s, "timeline.redefine", json!({"feature": "Round", "command": "solid.fillet", "params": params}));
    assert_eq!(error(&s, "Round"), None);
}

/// A pick on a face of a feature that failed names that feature: nothing is there to pick again until
/// it builds, and then the pick is found. A round on the lug's corner, and one on that round's end:
/// `size` 0 is refused as the lug's height or as the first round's radius, and in a design opened
/// again the words are the same. Where the lug's own outline was deleted, they still ask to pick again.
#[test]
fn a_pick_on_a_feature_that_failed_names_that_feature() {
    let design = |height: &str, radius: &str| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "size", "expression": "2 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": height, "operation": "new", "name": "Lug"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 1]], "radius": radius, "name": "First"}));
        // The middle of the round's top edge.
        let mid = 2.0 - std::f64::consts::SQRT_2;
        run(&mut s, "solid.fillet", json!({"edges": [[mid, mid, 2]], "radius": 0.5, "name": "Second"}));
        assert_eq!([error(&s, "First"), error(&s, "Second")], [None, None]);
        s
    };
    let named = |feature: &str, maker: &str| Some(solidcraft_doc::maker_failed_message(feature, maker));
    for (height, radius, failed) in [("2 mm", "size", "First"), ("size", "2 mm", "Lug")] {
        let mut s = design(height, radius);
        let picks = |s: &Session| ["First", "Second"].map(|n| s.doc.find_feature(n).unwrap().edge_names.clone());
        let saved = picks(&s);
        run(&mut s, "parameters.change", json!({"name": "size", "expression": "0 mm"}));
        let says = |s: &Session, when: &str| {
            assert!(error(s, failed).is_some_and(|e| solidcraft_doc::maker_failed_parts(&e).is_none()), "{failed} fails itself, {when}");
            if failed == "Lug" {
                assert_eq!(error(s, "First"), named("First", "Lug"), "{when}");
            }
            assert_eq!(error(s, "Second"), named("Second", failed), "{when}");
            assert_eq!(picks(s), saved, "{when}");
        };
        says(&s, "changed");
        let dir = tempfile::tempdir().unwrap();
        run(&mut s, "file.save", json!({"path": dir.path().join("failed.sc")}));
        let mut opened = crate::session();
        run(&mut opened, "doc.open", json!({"path": dir.path().join("failed.sc")}));
        says(&opened, "opened");
        run(&mut opened, "timeline.compute_all", json!({}));
        says(&opened, "computed again");
        run(&mut opened, "parameters.change", json!({"name": "size", "expression": "2 mm"}));
        assert_eq!(["Lug", "First", "Second"].map(|n| error(&opened, n)), [None, None, None], "{failed} builds again");
    }

    // Named as it is called now, and not named once it is suppressed and so no longer fails.
    let mut s = design("2 mm", "size");
    run(&mut s, "parameters.change", json!({"name": "size", "expression": "0 mm"}));
    run(&mut s, "timeline.rename", json!({"feature": "First", "name": "Corner"}));
    assert_eq!(error(&s, "Second"), named("Second", "Corner"));
    for suppressed in [true, false] {
        run(&mut s, "timeline.suppress", json!({"feature": "Corner", "suppressed": suppressed}));
        for computed in [false, true] {
            if computed {
                run(&mut s, "timeline.compute_all", json!({}));
            }
            let said = error(&s, "Second").expect("its pick is on a round that isn't there");
            assert_eq!(solidcraft_doc::maker_failed_parts(&said).is_none(), suppressed, "suppressed {suppressed}, computed {computed}: {said}");
        }
    }

    let mut s = design("2 mm", "2 mm");
    run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(error(&s, "Lug").is_some());
    assert!(reselect(&s, "First").is_some() && reselect(&s, "Second").is_some(), "{:?}, {:?}", error(&s, "First"), error(&s, "Second"));
}

/// A rounded clearance barely enters the walls of a pocket. Its small spherical caps
/// are new cut faces, even when their entire display mesh lies near a pocket plane.
#[test]
fn rounded_combine_corner_patches_keep_their_own_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Part"}));
    run(&mut s, "solid.box", json!({"corner":[10,10,5],"length":20,"width":20,"height":20,"operation":"cut","targets":["Part"],"name":"Pocket"}));
    run(&mut s, "solid.box", json!({"corner":[11.999,11.999,6.999],"length":16.002,"width":16.002,"height":10,"body_name":"Tool"}));
    let before = run(&mut s, "model.faces", json!({"body":"Part"}));
    let floor =
        before["faces"].as_array().unwrap().iter().find(|f| f["centroid"][2].as_f64().is_some_and(|z| (z - 5.0).abs() < 1e-8)).unwrap()["name"]
            .clone();
    run(&mut s, "solid.combine", json!({"target":"Part","tools":["Tool"],"operation":"cut","offset":2,"offset_edges":"round","name":"Clearance"}));
    let prefix = format!("F{}:", id(&s, "Clearance"));
    let after = run(&mut s, "model.faces", json!({"body":"Part"}));
    let faces = after["faces"].as_array().unwrap();
    let patches: Vec<_> = faces.iter().filter(|f| f["surface_type"] == "sphere").collect();
    assert!(!patches.is_empty(), "the clearance leaves corner patches");
    for patch in patches {
        assert!(patch["name"].as_str().unwrap().starts_with(&prefix), "{patch}");
    }
    assert!(faces.iter().any(|f| f["name"] == floor), "the unsplit pocket floor keeps {floor}: {after}");
}

fn symmetric_thicken_skin_copy() -> Session {
    let mut s = Session::default();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Low"})),
        ("sketch.line", json!({"points": [[20, 0], [-20, 0]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 50], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "High"})),
        ("sketch.line", json!({"points": [[0, 20], [0, -20]]})),
        ("sketch.finish", json!({})),
        ("surface.loft", json!({"sections": [{"sketch": "Low", "curves": ["l1"]}, {"sketch": "High", "curves": ["l1"]}]})),
        ("surface.thicken", json!({"bodies": ["Body1"], "thickness": "3 mm", "symmetric": true, "body_name": "Vane"})),
        ("solid.move", json!({"bodies": ["Vane"], "angle": "90 deg", "origin": [0, 0, 25], "copy": true})),
    ] {
        run(&mut s, command, params);
    }
    s
}

#[test]
fn new_symmetric_thicken_has_no_retired_skin_synonyms() {
    let s = symmetric_thicken_skin_copy();
    let state = s.model.state();
    for (body_name, suffix) in [("Vane", ""), ("Vane (2)", "@F5.1")] {
        let body = state.body(body_name).unwrap();
        let names = solidcraft_doc::naming::face_names(body);
        assert_eq!(names.len(), 6);
        assert!(names.contains(&format!("F3:side:l1{suffix}")));
        assert!(names.contains(&format!("F4:inner(F3:side:l1){suffix}")));
        for index in 0..names.len() {
            for number in [1, 2] {
                assert!(!solidcraft_doc::naming::face_has_name(body, index, &format!("F4:inner(F3:side:l1)#{number}{suffix}")));
            }
        }
    }
}

/// Reopen a saved shell selecting both skins by their names before the side-aware
/// symmetric Thicken history. Copying must carry these historical names too.
#[test]
fn saved_symmetric_thicken_skin_names_survive_a_copy_and_reopen() {
    let s = symmetric_thicken_skin_copy();
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["features"].as_array_mut().unwrap().push(json!({
        "id": 6, "name": "SavedShell", "type": "shell", "suppressed": false,
        "body": "Vane (2)", "thickness": "3 mm",
        "faces": [[0, 0, 25], [0, 0, 25]],
        "face_names": ["F4:inner(F3:side:l1)#1@F5.1", "F4:inner(F3:side:l1)#2@F5.1"]
    }));
    saved["next_id"] = json!(7);
    // This fixture predates this pending migration, even when built by a newer reader.
    saved.as_object_mut().unwrap().remove("format_pending");
    saved["format"] = json!("solidcraft/83");

    let mut cold = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let migrated: Value = serde_json::from_str(&cold.doc.to_json()).unwrap();
    let references = migrated["features"].as_array().unwrap().iter().find(|f| f["name"] == "SavedShell").unwrap()["face_names"].as_array().unwrap();
    let mut actual: Vec<_> = references.iter().map(|n| n.as_str().unwrap()).collect();
    actual.sort();
    assert_eq!(actual, ["F3:side:l1@F5.1", "F4:inner(F3:side:l1)@F5.1"]);
    run(&mut cold, "model.faces", json!({"body": "Vane (2)"}));
    assert_eq!(error(&cold, "SavedShell"), None);
    let state = cold.model.state();
    let body = state.body("Vane (2)").unwrap();
    assert!(solidcraft_kernel::measure(&body.body).unwrap().volume > 0.0);
    run(
        &mut cold,
        "solid.shell",
        json!({
            "body": "Vane", "faces": ["F3:side:l1", "F4:inner(F3:side:l1)"], "thickness": "3 mm"
        }),
    );
    // The Boolean regression separately asserts the join. Observe its result here to
    // distinguish a remaining geometry failure from lost saved references.
    let join = cold.execute("solid.combine", &json!({"target": "Vane", "tools": ["Vane (2)"], "operation": "join"}));
    eprintln!("vane join after restoring saved skin names: {join:?}");
}

/// An inner copy suffix belongs to the source face; only the outer one is an instance.
#[test]
fn saved_symmetric_thicken_skin_names_nested_copy() {
    let mut doc = (*symmetric_thicken_skin_copy().doc).clone();
    doc.features.truncate(3);
    let mut s = Session::new(doc);
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "angle": "90 deg", "copy": true}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Body1 (2)"], "thickness": "3 mm", "symmetric": true, "body_name": "Nested"}));
    run(&mut s, "solid.move", json!({"bodies": ["Nested"], "angle": "90 deg", "copy": true}));
    let copy = s.doc.features[3].id;
    let thicken = s.doc.features[4].id;
    let outer = s.doc.features[5].id;
    for format in ["solidcraft/83", "solidcraft/85"] {
        for (body, suffix) in [("Nested", String::new()), ("Nested (2)", format!("@F{outer}.1"))] {
            let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
            saved["features"].as_array_mut().unwrap().push(json!({
                "id": 100, "name": "SavedShell", "type": "shell", "suppressed": false,
                "body": body, "thickness": "3 mm", "faces": [[0, 0, 25], [0, 0, 25]],
                "face_names": [format!("F{thicken}:inner(F3:side:l1@F{copy}.1)#1{suffix}"),
                               format!("F{thicken}:inner(F3:side:l1@F{copy}.1)#2{suffix}")]
            }));
            saved["next_id"] = json!(101);
            saved.as_object_mut().unwrap().remove("format_pending");
            saved["format"] = json!(format);
            let reopened = solidcraft_doc::Document::from_json(&saved.to_string()).unwrap();
            let migrated: Value = serde_json::from_str(&reopened.to_json()).unwrap();
            let refs = &migrated["features"].as_array().unwrap().last().unwrap()["face_names"];
            let mut actual: Vec<_> = refs.as_array().unwrap().iter().map(|name| name.as_str().unwrap().to_owned()).collect();
            actual.sort();
            let mut expected = vec![format!("F3:side:l1@F{copy}.1{suffix}"), format!("F{thicken}:inner(F3:side:l1@F{copy}.1){suffix}")];
            expected.sort();
            assert_eq!(actual, expected, "{format}: {body}");
            let mut cold = Session::new(reopened);
            run(&mut cold, "model.faces", json!({"body": body}));
            assert_eq!(error(&cold, "SavedShell"), None, "{format}: {body}");
            let state = cold.model.state();
            let built = state.body(body).unwrap();
            assert!(solidcraft_kernel::measure(&built.body).unwrap().volume > 0.0);
        }
    }
}

/// #7595: old offset-cut names numbered both the wall and the two `top` caps.
/// A cap now called bottom is recovered only at the original, unique exact edge.
#[test]
fn old_numbered_cap_and_wall_names_reopen_at_their_exact_edge() {
    for (z, number) in [(-10, 1), (10, 2)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 20, "direction": "symmetric", "name": "Extrude"}));
        let producer = id(&s, "Extrude");
        let body = s.model.state().bodies[0].name.clone();
        run(&mut s, "solid.chamfer", json!({"edges": [[0, 10, z]], "distance": 1, "name": "Round"}));
        let saved = format!("F{producer}:side:c1#1|F{producer}:top#{number}");
        let reopened = rod_round_reopened(&s, &saved, [0., 10., z as f64]);
        assert_eq!(error(&reopened, "Round"), None);
        // Cylinder pi R²h minus the annular wedge:
        // integral_0^1 pi (R² - (R-t)²) dt = pi (R - 1/3).
        let expected = std::f64::consts::PI * (2000. - 10. + 1. / 3.);
        assert!(has_volume(&reopened, &body, expected));
        let opposite_z = -z;
        assert!(solid_at(&reopened, [9.9, 0., opposite_z as f64 + if opposite_z < 0 { 0.1 } else { -0.1 }]));
        assert!(!solid_at(&reopened, [9.9, 0., z as f64 + if z < 0 { 0.1 } else { -0.1 }]));
        // A stale pick outside the body cannot select either cap by its old ordinal.
        let lost = rod_round_reopened(&s, &saved, [0., 10., 22.]);
        assert_eq!(reselect(&lost, "Round").as_deref(), Some(saved.as_str()));
    }
}

#[test]
fn numbered_face_projection_recovers_one_of_two_edges_between_whole_faces() {
    for pick in [Vec3::new(0., -10., 4.), Vec3::new(0., 10., 4.)] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 8, "body_name": "Half"}));
        run(&mut s, "solid.box", json!({"corner": [0, -20, -1], "length": 20, "width": 40, "height": 10, "operation": "cut"}));
        let original = {
            let state = s.model.state();
            let body = state.body("Half").unwrap();
            let names = solidcraft_doc::naming::edge_names(body);
            let mut edges = (0..body.body.topology().edge_count())
                .filter(|&edge| solidcraft_kernel::edge_distance(&body.body, edge, pick).unwrap().is_some_and(|distance| distance < 1e-8));
            let edge = edges.next().unwrap();
            assert!(edges.next().is_none());
            names[edge].clone()
        };
        assert!(original.contains('~'), "{original}");
        let whole = original.rsplit_once('~').unwrap().0;
        let (left, right) = whole.split_once('|').unwrap();
        let legacy = format!("{left}#1|{right}");
        let profile = run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Projection"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Half", "edge": [pick.x, pick.y, pick.z]}]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        sketch.links[0].edge_name = Some(legacy.clone());
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection"), None);
        let state = cold.model.state();
        let projected = &state.sketch(profile).unwrap().sketch;
        assert!(!projected.links[0].lost);
        assert_eq!(projected.links[0].edge_name.as_deref(), Some(legacy.as_str()));
        let hit = solidcraft_doc::naming::locate_edge(state.body("Half").unwrap(), &original, pick).unwrap();
        assert!(hit.on_point);
        assert_eq!(
            serde_json::to_value(&projected.curves).unwrap(),
            serde_json::to_value(&s.model.state().sketch(profile).unwrap().sketch.curves).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&projected.points).unwrap(),
            serde_json::to_value(&s.model.state().sketch(profile).unwrap().sketch.points).unwrap()
        );
        // A radius-10 half-disc extruded 8 mm: (pi * 10² / 2) * 8.
        assert!(has_volume(&cold, "Half", 400. * std::f64::consts::PI));

        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Half".into(), at: Vec3::new(0., 0., 4.) };
        let mut missing = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        missing.refresh();
        assert!(error(&missing, "Projection").is_some(), "a point inside the planar face identifies neither rim");
    }
}

/// The two cross-bore rims share whole faces; an edit must retain the exact pick.
#[test]
fn numbered_cross_bore_projection_survives_edit_and_reopen() {
    for sign in [-1., 1.] {
        let mut s = crate::session();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "body_name": "Bar"}));
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 40, "base": [-20, 0, 15], "axis": "X", "operation": "cut", "targets": ["Bar"]}));
        // x² + y² = 100 and y² + (z - 15)² = 25: y = 3, z = 19,
        // x = ±sqrt(91). Each sign belongs to a different closed intersection curve.
        let pick = Vec3::new(sign * 91_f64.sqrt(), 3., 19.);
        let original = {
            let state = s.model.state();
            let body = state.body("Bar").unwrap();
            let names = solidcraft_doc::naming::edge_names(body);
            let mut edges = (0..body.body.topology().edge_count())
                .filter(|&edge| solidcraft_kernel::edge_distance(&body.body, edge, pick).unwrap().is_some_and(|d| d <= body.body.tolerance()));
            let edge = edges.next().unwrap();
            assert!(edges.next().is_none());
            names[edge].clone()
        };
        let (whole, _) = original.rsplit_once('~').expect("two rims between the same faces");
        let (left, right) = whole.split_once('|').unwrap();
        let legacy = format!("{left}#1|{right}");
        let profile = run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Projection"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Bar", "edge": [pick.x, pick.y, pick.z]}]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        sketch.links[0].edge_name = Some(legacy.clone());
        // Emulate the exact pick stored by the older design, away from a tessellation vertex.
        sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Bar".into(), at: pick };
        let saved_source = sketch.links[0].source.clone();
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection"), None);
        let expected = cold.model.state().sketch(profile).unwrap().sketch.clone();
        assert!(!expected.links[0].lost);
        run(&mut cold, "sketch.edit", json!({"sketch": "Projection"}));
        run(&mut cold, "sketch.line", json!({"points": [[20, 20], [21, 20]]}));
        run(&mut cold, "sketch.finish", json!({}));
        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&cold.doc.to_json()).unwrap());
        reopened.model.no_cache = true;
        reopened.refresh();
        assert_eq!(error(&reopened, "Projection"), None);
        let state = reopened.model.state();
        let actual = &state.sketch(profile).unwrap().sketch;
        assert!(!actual.links[0].lost);
        assert_eq!(actual.links[0].edge_name.as_deref(), Some(legacy.as_str()));
        assert_eq!(actual.links[0].source, saved_source);
        // Compare only the projected curves: the edit also added an unrelated line.
        for index in expected.link_curves(&expected.links[0].id) {
            assert_eq!(actual.curves[index], expected.curves[index]);
            assert_eq!(actual.curve_link_geom(index), expected.curve_link_geom(index));
        }
        let body = state.body("Bar").unwrap();
        let hit = solidcraft_doc::naming::locate_edge(body, &original, pick).unwrap();
        assert!(hit.on_point);
        assert!(solidcraft_kernel::edge_distance(&body.body, hit.edge, Vec3::new(-pick.x, pick.y, pick.z)).unwrap().unwrap() > 1.);
    }
}

#[test]
fn saved_center_on_numbered_whole_cylinder_edge_reopens() {
    let mut s = crate::session_new(solidcraft_doc::Document::default());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "name": "Cylinder"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [10, 0, 20]}, "name": "Center"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = saved["features"].as_array_mut().unwrap();
    let center = features.iter_mut().find(|f| f["name"] == "Center").unwrap();
    let canonical = center["def"]["of"]["name"].as_str().unwrap().to_string();
    assert!(canonical.contains(":side:c1"), "{canonical}");
    let old = canonical.replace(":side:c1", ":side:c1#2");
    center["def"]["of"]["name"] = json!(old);
    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    cold.model.no_cache = true;
    cold.refresh();
    assert_eq!(error(&cold, "Center"), None);
    let state = cold.model.state();
    let body = state.body("Body1").unwrap();
    let at = Vec3::new(10.0, 0.0, 20.0);
    assert!(solidcraft_doc::naming::locate_edge(body, &canonical, at).is_ok());
    // Only the construction reference may recover the supporting circle.
    assert!(solidcraft_doc::naming::locate_edge(body, &old, at).is_err());
    // Cylinder: pi r² h = 2000 pi mm³; the construction point adds no material.
    assert!((volume_of(&cold, "Body1") - 2000.0 * std::f64::consts::PI).abs() < 1e-7);
    assert!(solidcraft_doc::naming::locate_edge(body, &old, Vec3::new(10.0, 0.0, 10.0)).is_err());
}

#[test]
fn saved_fillet_on_numbered_cylinder_rim_reopens() {
    let mut s = crate::session_new(solidcraft_doc::Document::default());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "name": "Cylinder"}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20]], "radius": 1, "name": "Round"}));
    assert_eq!(error(&s, "Round"), None);
    let expected_volume = volume_of(&s, "Body1");
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let round = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Round").unwrap();
    let canonical = round["edge_names"][0].as_str().unwrap();
    assert!(canonical.contains(":side:c1") && canonical.contains(":top"), "{canonical}");
    // A numbered face piece recovers the unique rim between today's whole faces.
    let old = canonical.replace(":side:c1", ":side:c1#2");
    round["edge_names"] = json!([old]);
    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    cold.model.no_cache = true;
    cold.refresh();
    assert_eq!(error(&cold, "Round"), None);
    assert_eq!(reselect(&cold, "Round"), None);
    // Renaming the same rim must preserve the fillet's material result.
    assert!((volume_of(&cold, "Body1") - expected_volume).abs() < 1e-7);
}

#[test]
fn numbered_round_wall_pattern_axis_reopens_on_the_same_rim() {
    let mut s = crate::session_new(solidcraft_doc::Document::default());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Cylinder"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 0], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "join", "name": "Boss"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Boss"], "axis": {"edge": [0, 10, 5]}, "count": 4, "name": "Ring"}));
    let check = |s: &Session| {
        assert_eq!(error(s, "Ring"), None);
        assert_eq!(reselect(s, "Ring"), None);
        // Cylinder pi*10²*5 plus four bosses pi*1²*2 = 508*pi mm³.
        assert!(has_volume(s, "Body1", 508.0 * std::f64::consts::PI), "{:?}", volumes(s));
        for at in [[5.0, 0.0, 6.0], [0.0, 5.0, 6.0], [-5.0, 0.0, 6.0], [0.0, -5.0, 6.0]] {
            assert!(solid_at(s, at), "missing boss at {at:?}");
        }
        assert!(!solid_at(s, [0.0, 0.0, 6.0]));
    };
    check(&s);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let ring = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Ring").unwrap();
    let axis = &mut ring["pattern"]["axis_ref"];
    let canonical = axis["name"].as_str().unwrap().to_string();
    assert!(canonical.contains(":side:c1") && canonical.contains(":top"), "{canonical}");
    let old = canonical.replace(":side:c1", ":side:c1#2");
    axis["name"] = json!(old);
    let reopen = |saved: &Value| {
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        cold
    };
    let cold = reopen(&saved);
    check(&cold);
    let state = cold.model.state();
    let body = state.body("Body1").unwrap();
    assert!(solidcraft_doc::naming::locate_edge(body, &canonical, Vec3::new(0.0, 10.0, 5.0)).is_ok());
    assert!(solidcraft_doc::naming::locate_edge(body, &old, Vec3::new(0.0, 10.0, 5.0)).is_err());
    // Same saved name, but a pick halfway down the wall cannot recover the rim axis.
    let ring = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Ring").unwrap();
    ring["pattern"]["axis_ref"]["at"] = json!([10, 0, 2.5]);
    let refused = reopen(&saved);
    assert_eq!(reselect(&refused, "Ring").as_deref(), Some(old.as_str()));
}

/// A former half of a shelled cylinder still defines the same supporting axis (#5553).
#[test]
fn saved_numbered_shell_wall_axis_reopens() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "name": "Cylinder"}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 20]], "thickness": 2, "direction": "inside", "name": "Shell"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [8, 0, 10]}, "name": "Axis"}));
    let expected_axis = crate::view::construction_axes(&s);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let axis = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Axis").unwrap();
    axis["def"]["face"]["name"] = json!("F2:inner:F1:side#1");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    reopened.refresh();
    assert_eq!(error(&reopened, "Axis"), None);
    assert_eq!(crate::view::construction_axes(&reopened), expected_axis);
    let state = reopened.model.state();
    let hit = solidcraft_doc::naming::locate_face(&state, "F2:inner(F1:side)", Vec3::new(8., 0., 10.)).unwrap();
    let body = &state.bodies[hit.body];
    assert_eq!(solidcraft_doc::naming::face_names(body)[hit.face], "F2:inner(F1:side)");
    // Outer cylinder minus the open cavity: pi * (10² * 20 - 8² * 18).
    let expected = std::f64::consts::PI * (100. * 20. - 64. * 18.);
    assert!((solidcraft_kernel::measure(&body.body).unwrap().volume - expected).abs() < 1e-6);
    // Moving the saved pick away from the cylinder must not attach by name alone.
    saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Axis").unwrap()["def"]["face"]["at"] = json!([7, 0, 10]);
    let mut moved = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    moved.refresh();
    assert_eq!(reselect(&moved, "Axis").as_deref(), Some("F2:inner:F1:side#1"));
}

/// #38864: a tube 60 mm across and 150 mm tall with four side ports `d` across at z = 60, shelled
/// 2.5 mm with its ends and ports open, and a 1 mm chamfer on the open top's inner rim. From
/// `d` = 2 · 30 / √2 ≈ 42.43 mm the ports meet on the tube's wall and split it in two before the
/// shell, so the shell names its inner walls after the pieces they offset
/// (`F4:inner(F1:side#[F1:top])`); from 2 · (27.5 / √2 + 2.5) ≈ 43.89 mm the bores meet inside and
/// split the inner wall too. The chamfer picked at 40 mm keeps its edge at 44 mm, and the one picked
/// at 44 mm keeps it at 40 mm: the rim is the same circle, 55 mm across at z = 150. The chamfer takes
/// the ring that a 1 x 1 triangle sweeps about the axis: by Pappus, its area 1/2 times the path of its
/// centroid, 2π · (27.5 + 1/3).
#[test]
fn a_chamfer_on_a_shelled_tube_keeps_its_rim_when_the_ports_split_the_wall() {
    let tube = |d: &str| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "d", "expression": d, "unit": "mm"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "diameter": 60, "height": 150, "operation": "new", "name": "Tube"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 60], "axis": [1, 0, 0], "diameter": "d", "height": 70, "operation": "join", "name": "Port"}),
        );
        run(&mut s, "solid.pattern.circular", json!({"features": ["Port"], "axis": "z", "count": 4, "name": "Ports"}));
        let open = json!([[0, 0, 150], [0, 0, 0], [70, 0, 60], [-70, 0, 60], [0, 70, 60], [0, -70, 60]]);
        run(&mut s, "solid.shell", json!({"faces": open, "thickness": 2.5, "name": "Shell"}));
        let shelled = volume_of(&s, "Body1");
        run(&mut s, "solid.chamfer", json!({"edges": [[27.5, 0, 150]], "distance": 1, "name": "Rim"}));
        (s, shelled)
    };
    let ring = std::f64::consts::PI * (27.5 + 1.0 / 3.0);
    let rim = |s: &Session| s.doc.feature(id(s, "Rim")).unwrap().edge_names.clone();
    let (mut at40, shelled40) = tube("40 mm");
    let (mut at44, shelled44) = tube("44 mm");
    assert_eq!(rim(&at40), ["F1:top|F4:inner(F1:side)"]);
    assert_eq!(rim(&at44), ["F1:top|F4:inner(F1:side#[F1:top])"]);
    change(&mut at40, "d", "44 mm");
    change(&mut at44, "d", "40 mm");
    for (s, shelled, what) in [(&at40, shelled44, "picked at 40 mm, built at 44 mm"), (&at44, shelled40, "picked at 44 mm, built at 40 mm")] {
        assert_eq!(error(s, "Rim"), None, "{what}");
        let v = volume_of(s, "Body1");
        assert!((v - (shelled - ring)).abs() < 1e-6, "{what}: {v} mm³, expected {} mm³", shelled - ring);
    }
}

/// #4361: a tangent plane saved on the extension's separate cylindrical wall still
/// touches that surface after the kernel merges it into the base's wall.
#[test]
fn saved_tangent_plane_follows_a_verified_merged_surface_alias() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "name": "Base"}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "start_offset": 10, "operation": "join", "name": "Extension"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [5, 0, 15]}, "name": "Touch"}));
    let old_name = format!("F{}:side:c", id(&s, "Extension"));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let touch = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Touch").unwrap();
    touch["plane"]["face"]["name"] = json!(old_name);
    let cold = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(error(&cold, "Touch"), None);
    assert!(cold.model.results.iter().all(|r| r.error.is_none()));
    let state = cold.model.state();
    let pick = Vec3::new(5.0, 0.0, 15.0);
    let hit = solidcraft_doc::naming::merged_surface_face(&state, &old_name, pick).unwrap();
    let body = &state.bodies[hit.body];
    assert_eq!(solidcraft_doc::naming::face_names(body)[hit.face], format!("F{}:side:c", id(&cold, "Base")));
    let plane = crate::view::construction_planes(&cold).into_iter().find(|p| p.1 == "Touch").unwrap().2;
    assert!(cad_geom::sketch::plane_normal(&plane).x > 1.0 - 1e-10);
    assert!((plane.origin.x - 5.0).abs() < 1e-10);
    // Two joined cylinders: pi * r² * (h1 + h2) = 500 pi mm³.
    assert!(has_volume(&cold, "Body1", 500.0 * std::f64::consts::PI));
    // The strict material-face lookup still refuses the enlarged face.
    assert!(solidcraft_doc::naming::locate_face(&state, &old_name, pick).is_none());
    assert!(solidcraft_doc::naming::merged_surface_face(&state, &old_name, Vec3::new(6.0, 0.0, 15.0)).is_none());
    assert!(solidcraft_doc::naming::merged_surface_face(&state, "F999:side:c", pick).is_none());
    let mut ambiguous = (*state).clone();
    ambiguous.bodies.push(body.clone());
    assert!(solidcraft_doc::naming::merged_surface_face(&ambiguous, &old_name, pick).is_none());
}

/// #11588: the round wall's old half number also occurs inside the chamfer's name.
#[test]
fn numbered_round_wall_inside_a_chamfer_projection_reopens() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20, "name": "Cylinder"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 0, 20]], "distance": 1, "name": "Rim"}));
    let projection = run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Projection"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Body1", "edge": [0, 10, 19]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let state = s.model.state();
    let expected = &state.sketch(projection).unwrap().sketch;
    for number in [1, 2] {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(projection).unwrap().kind else { panic!("sketch") };
        sketch.links[0].edge_name = Some(format!("F2:side:c1#{number}|F3:blend:F2:side:c1#{number}|F2:top"));
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        assert_eq!(error(&cold, "Projection"), None);
        let reopened = cold.model.state();
        let actual = &reopened.sketch(projection).unwrap().sketch;
        assert!(actual.links.iter().all(|link| !link.lost));
        assert_eq!(actual.curves, expected.curves);
        assert_eq!(actual.points, expected.points);
        // Cylinder 2000π, minus the top annular wedge:
        // ∫[0,1] π(100 - (10-t)^2) dt = 29π/3.
        assert!(has_volume(&cold, "Body1", (2000.0 - 29.0 / 3.0) * std::f64::consts::PI));
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(projection).unwrap().kind else { panic!("sketch") };
        sketch.links[0].source = solidcraft_sketch::LinkSource::Edge { body: "Body1".into(), at: Vec3::new(0., 10.01, 19.) };
        let refused = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        assert!(error(&refused, "Projection").is_some(), "a nearby edge is not the saved edge");
    }
}

/// Inserting a chamfer before an existing mirror reverses their id order. The old colon
/// spelling puts the mirror suffix on the blend itself, despite its smaller feature id.
#[test]
fn saved_projection_of_a_chamfer_inserted_before_a_mirror_reopens() {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": "YZ", "name": "Mirror"}));
    run(&mut s, "timeline.roll_to", json!({"feature": "Block"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[40, 15, 10]], "distance": 1, "name": "Chamfer"}));
    run(&mut s, "timeline.roll_to", json!({}));
    assert!(id(&s, "Chamfer") > id(&s, "Mirror"));
    let profile = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Projection"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [-40, 15, 9]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let state = s.model.state();
    let expected = state.sketch(profile).unwrap().sketch.clone();
    let block = id(&s, "Block");
    let chamfer = id(&s, "Chamfer");
    let mirror = id(&s, "Mirror");
    let old = format!("F{block}:side:l2@F{mirror}.1|F{chamfer}:blend:F{block}:side:l2|F{block}:top@F{mirror}.1");
    for on_edge in [true, false] {
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(profile).unwrap().kind else { panic!("sketch") };
        sketch.links[0].edge_name = Some(old.clone());
        if !on_edge {
            let solidcraft_sketch::LinkSource::Edge { at, .. } = &mut sketch.links[0].source else { panic!("edge") };
            at.z += 3.0;
        }
        let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        cold.model.no_cache = true;
        cold.refresh();
        if !on_edge {
            assert!(error(&cold, "Projection").is_some());
            continue;
        }
        assert_eq!(error(&cold, "Projection"), None);
        let reopened = cold.model.state();
        let actual = &reopened.sketch(profile).unwrap().sketch;
        assert!(actual.links.iter().all(|link| !link.lost));
        assert_eq!(actual.curves, expected.curves);
        assert_eq!(actual.points, expected.points);
        // Each block loses a triangular prism: (1 * 1 / 2) * 30 = 15 mm³.
        let volume = run(&mut cold, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 23970.0).abs() < 1e-5, "{volume}");
    }
}

/// An 80 × 40 × 30 box with a dimension on an annotation plane between its two vertical front
/// edges, at x = 0 and x = 80: it reads 80, and names the second edge `F1:+x|F1:-y`.
fn box_with_dimension() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let plane = run(&mut s, "annotation.plane.add", json!({"on": {"view": "front"}}))["plane"].as_u64().unwrap();
    run(
        &mut s,
        "sketch.dimension",
        json!({"sketch": plane, "entities": [{"edge": [0, 0, 15], "body": "Box"}, {"edge": [80, 0, 15], "body": "Box"}], "text_at": [40, -15]}),
    );
    assert_eq!(dimension(&mut s), ("ok".to_string(), "80".to_string()));
    s
}

/// The one annotation dimension's status and text.
fn dimension(s: &mut Session) -> (String, String) {
    let listed = run(s, "annotation.list", json!({"kind": "dimension"}));
    let items = listed["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{listed}");
    (items[0]["status"].as_str().unwrap().to_string(), items[0]["text"].as_str().unwrap().to_string())
}

/// #29400: Press Pull (an Extrude from a face that joins or cuts the face's own body, starting on
/// the face) moves the face as Offset Face does. The face it leaves is the extrude's far cap, named
/// `F<extrude>:top` or `:bottom`; it also answers to the name of the face that was pushed, so a
/// dimension on one of that face's edges follows it instead of reading lost.
#[test]
fn a_pushed_face_still_answers_to_the_name_it_had() {
    let pushes = [
        ("solid.press_pull", json!({"face": [80, 20, 15], "face_body": "Box", "distance": 10}), "top", "90"),
        ("solid.press_pull", json!({"face": [80, 20, 15], "face_body": "Box", "distance": -10}), "bottom", "70"),
        ("solid.extrude", json!({"face": [80, 20, 15], "face_body": "Box", "distance": 10, "operation": "join"}), "top", "90"),
        (
            "solid.extrude",
            json!({"face": [80, 20, 15], "face_body": "Box", "distance": 10, "operation": "cut", "direction": "negative"}),
            "bottom",
            "70",
        ),
    ];
    for (command, params, cap, reads) in pushes {
        let mut s = box_with_dimension();
        let pushed = run(&mut s, command, params.clone())["feature"].as_u64().unwrap();
        assert_eq!(dimension(&mut s), ("ok".to_string(), reads.to_string()), "{command} {params}");
        assert_eq!(run(&mut s, "annotation.check", json!({}))["findings"], json!([]), "{command} {params}");
        // The face keeps the name its feature gives it; the pushed face's name is one more.
        let faces = names(&s, "Box");
        assert!(
            faces.contains(&(format!("F{pushed}:{cap}"), true)) && !faces.iter().any(|(name, _)| name == "F1:+x"),
            "{command} {params}: {faces:?}"
        );
        assert!(faces.iter().all(|(_, exact)| *exact), "{command} {params}: {faces:?}");
        // By that name a command finds the face where it is now.
        run(&mut s, "solid.offset_face", json!({"faces": ["F1:+x"], "body": "Box", "distance": 5}));
        let moved: f64 = reads.parse::<f64>().unwrap() + 5.0;
        assert_eq!(dimension(&mut s), ("ok".to_string(), format!("{moved}")), "{command} {params}");
    }
}

/// A face pushed twice answers to the names it had before each push.
#[test]
fn a_face_pushed_twice_answers_to_its_first_name() {
    let mut s = box_with_dimension();
    let first = run(&mut s, "solid.press_pull", json!({"face": [80, 20, 15], "face_body": "Box", "distance": 10}))["feature"].as_u64().unwrap();
    run(&mut s, "solid.press_pull", json!({"face": [90, 20, 15], "face_body": "Box", "distance": -25}));
    assert_eq!(dimension(&mut s), ("ok".to_string(), "65".to_string()));
    run(&mut s, "solid.offset_face", json!({"faces": [format!("F{first}:top")], "body": "Box", "distance": 1}));
    assert_eq!(dimension(&mut s), ("ok".to_string(), "66".to_string()));
    // Rebuilt from the saved design, the names are the same.
    let mut cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(dimension(&mut cold), ("ok".to_string(), "66".to_string()));
}

/// Only an extrude that starts on the face it was made from, into or out of that face's own body,
/// pushes the face. A new body leaves the face where it was; an extrude that starts off the face
/// or runs both ways from it builds other faces, and the face it buries is gone, as on main.
#[test]
fn an_extrude_that_does_not_start_on_its_face_or_makes_a_new_body_pushes_no_face() {
    let mut s = box_with_dimension();
    run(&mut s, "solid.extrude", json!({"face": [80, 20, 15], "face_body": "Box", "distance": 10, "operation": "new", "body_name": "Pad"}));
    assert_eq!(dimension(&mut s), ("ok".to_string(), "80".to_string()));
    assert!(names(&s, "Box").iter().any(|(name, _)| name == "F1:+x"));
    for extent in [json!({"start_offset": -5, "distance": 15}), json!({"distance": 10, "distance2": 5})] {
        let mut s = box_with_dimension();
        let mut params = json!({"face": [80, 20, 15], "face_body": "Box", "operation": "join"});
        for (key, value) in extent.as_object().unwrap() {
            params[key] = value.clone();
        }
        run(&mut s, "solid.extrude", params.clone());
        assert_eq!(dimension(&mut s).0, "lost", "{params}");
        assert!(s.execute("solid.offset_face", &json!({"faces": ["F1:+x"], "body": "Box", "distance": 5})).is_err(), "{params}");
    }
}

/// #32693: a round on a pocket's four upright corner edges, picked at their middles. The plate
/// made 2 mm thicker lifts the pocket, so each pick then lies at the lower end of its edge, where
/// the pocket's floor edges meet it; the boss made 2 mm shorter after that puts the body's box
/// back where it was when the picks were made. With the box unchanged the picks were taken as
/// they stood, and two of the four rounds went to floor edges, with no warning. The named edges
/// are rounded, as in a part built at those sizes from the start:
/// 120 · 80 · 10 + π · 15² · 13 − 4 · (20 · 30 − (4 − π) · 3²) = 93744 + 2889π mm³.
#[test]
fn a_round_stays_on_its_named_edges_when_two_edits_leave_the_bodys_box_as_it_was() {
    let build = |t: f64, h: f64, pick_z: f64| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "T", "expression": format!("{t} mm")}));
        run(&mut s, "parameters.add", json!({"name": "H", "expression": format!("{h} mm")}));
        run(&mut s, "solid.box", json!({"corner": [-60, -40, 0], "length": 120, "width": 80, "height": "T", "body_name": "Mount", "name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 15, "height": "H", "base": [0, 0, "T"], "axis": "Z", "operation": "join", "name": "Boss"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-50, -15, "T - 4 mm"], "length": 20, "width": 30, "height": 4, "operation": "cut", "name": "Pocket"}),
        );
        let edges: Vec<[f64; 3]> = [(-50.0, -15.0), (-50.0, 15.0), (-30.0, -15.0), (-30.0, 15.0)].iter().map(|(x, y)| [*x, *y, pick_z]).collect();
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 3, "name": "PocketCorners"}));
        s
    };
    let volume = |s: &Session| {
        let state = s.world_state().unwrap();
        solidcraft_kernel::measure(&state.body("Mount").unwrap().body).unwrap().volume
    };
    let want = 93744.0 + 2889.0 * std::f64::consts::PI;
    let fresh = build(10.0, 13.0, 8.0);
    assert!((volume(&fresh) - want).abs() < 1e-6 * want, "built at these sizes: {}", volume(&fresh));
    for order in [["T", "H"], ["H", "T"]] {
        let mut s = build(8.0, 15.0, 6.0);
        for name in order {
            change(&mut s, name, if name == "T" { "10 mm" } else { "13 mm" });
        }
        assert_eq!(error(&s, "PocketCorners"), None, "{order:?}");
        let got = volume(&s);
        assert!((got - want).abs() < 1e-6 * want, "{order:?}: {got}, want {want}");
        // No round on a floor edge: the floor still meets each wall along a sharp edge.
        let rounds: Vec<String> = names(&s, "Mount").into_iter().map(|(name, _)| name).filter(|name| name.contains("blend(")).collect();
        assert_eq!(rounds.len(), 4, "{order:?}: {rounds:?}");
        assert!(rounds.iter().all(|name| !name.contains("bottom")), "{order:?}: {rounds:?}");
    }
}

/// `pocket-corner-rounds-0.64.0.sc` was saved by the SolidCraft 0.64.0 release CLI: the part of
/// the test above after T 8 → 10 and H 15 → 13, when two of the pocket's four rounds had gone to
/// floor edges (#32693): 102871.55 mm³. Opened now, the rebuild says the part came out
/// differently and keeps it as saved; Undo shows it rebuilt, the four corner edges rounded.
#[test]
fn a_pocket_round_saved_on_floor_edges_by_0_64_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pocket-corner-rounds-0.64.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &Session| {
        let state = s.world_state().unwrap();
        solidcraft_kernel::measure(&state.body("Mount").unwrap().body).unwrap().volume
    };
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 102_871.552_339_868), "shown as 0.64.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Mount came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 102_871.552_339_868), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 93744.0 + 2889.0 * std::f64::consts::PI), "{rebuilt}");
    let rounds: Vec<String> = names(&opened, "Mount").into_iter().map(|(name, _)| name).filter(|name| name.contains("blend(")).collect();
    assert!(rounds.len() == 4 && rounds.iter().all(|name| !name.contains("bottom")), "{rounds:?}");
}

/// #32693, a dogbone: its edges are found as a round's are, so reliefs on the pocket's four
/// upright corners stay there after T 8 → 10 and H 15 → 13 in either order, the part that built
/// at those sizes from the start. Two of the four went to floor edges before.
/// `pocket-corner-dogbones-0.64.0.sc` is that part saved by the SolidCraft 0.64.0 release CLI
/// after the two edits (102572.47 mm³): a dogbone runs no blend, so its own fingerprint salt
/// rebuilds it on open; it says the part came out differently, and Undo shows it rebuilt.
#[test]
fn dogbones_stay_on_their_named_edges_when_two_edits_leave_the_bodys_box_as_it_was() {
    let build = |t: f64, h: f64, pick_z: f64| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "T", "expression": format!("{t} mm")}));
        run(&mut s, "parameters.add", json!({"name": "H", "expression": format!("{h} mm")}));
        run(&mut s, "solid.box", json!({"corner": [-60, -40, 0], "length": 120, "width": 80, "height": "T", "body_name": "Mount", "name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 15, "height": "H", "base": [0, 0, "T"], "axis": "Z", "operation": "join", "name": "Boss"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-50, -15, "T - 4 mm"], "length": 20, "width": 30, "height": 4, "operation": "cut", "name": "Pocket"}),
        );
        let edges: Vec<[f64; 3]> = [(-50.0, -15.0), (-50.0, 15.0), (-30.0, -15.0), (-30.0, 15.0)].iter().map(|(x, y)| [*x, *y, pick_z]).collect();
        run(&mut s, "solid.dogbone", json!({"edges": edges, "diameter": 6, "name": "Reliefs"}));
        s
    };
    let volume = |s: &Session| {
        let state = s.world_state().unwrap();
        solidcraft_kernel::measure(&state.body("Mount").unwrap().body).unwrap().volume
    };
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let want = volume(&build(10.0, 13.0, 8.0));
    // four reliefs down the pocket's 4 mm depth take less than the plain pocket's part
    let plain = 120.0 * 80.0 * 10.0 + std::f64::consts::PI * 225.0 * 13.0 - 2400.0;
    assert!(want < plain && want > plain - 4.0 * 4.0 * std::f64::consts::PI * 9.0, "{want}");
    for order in [["T", "H"], ["H", "T"]] {
        let mut s = build(8.0, 15.0, 6.0);
        for name in order {
            change(&mut s, name, if name == "T" { "10 mm" } else { "13 mm" });
        }
        assert_eq!(error(&s, "Reliefs"), None, "{order:?}");
        assert!(near(volume(&s), want), "{order:?}: {} against {want}", volume(&s));
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pocket-corner-dogbones-0.64.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&opened);
    assert!(near(saved, 102_572.466_223_204), "shown as 0.64.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Mount came out differently"), "{said}");
    assert!(near(volume(&opened), saved), "kept as saved: {}", volume(&opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!(near(volume(&opened), want), "rebuilt: {} against {want}", volume(&opened));
}

/// One piece of a split face pushed: the name its sketch found it by finds the other piece too,
/// so no one face of the body before is the pushed one, and the other piece still has the face's
/// name afterwards. The face the push left answers only to its own name, as on main: by the
/// pushed piece's name nothing moves it.
#[test]
fn a_pushed_piece_of_a_split_face_takes_no_name_while_another_piece_has_the_face_s() {
    let mut s = Session::default();
    block(&mut s);
    slot(&mut s, 5.0);
    let body = s.model.state().bodies[0].name.clone();
    let before = listed(&mut s, &body);
    let (pushed, other) = (named_at(&before, [7.5, 15.0, 10.0]), named_at(&before, [32.5, 15.0, 10.0]));
    assert_ne!(pushed, other, "{before:?}");
    let push = run(&mut s, "solid.press_pull", json!({"face": [7.5, 15, 10], "face_body": body, "distance": 5}))["feature"].as_u64().unwrap();
    let after = listed(&mut s, &body);
    assert_eq!(named_at(&after, [7.5, 15.0, 15.0]), format!("F{push}:top"), "{after:?}");
    let _ = s.execute("solid.offset_face", &json!({"faces": [pushed], "body": body, "distance": 1}));
    let moved = listed(&mut s, &body);
    assert_eq!(named_at(&moved, [7.5, 15.0, 15.0]), format!("F{push}:top"), "{moved:?}");
}

/// #11196: two pocket floors share a cap stem but their neighbour-qualified names are
/// distinct. Both saved wall halves together recover the whole rim; either alone asks again.
#[test]
fn numbered_round_wall_rim_keeps_its_qualified_cap_on_reopen() {
    let mut s = crate::session();
    block(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
    for x in [10, 30] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 15], "radius": 3}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 4, "start_offset": 6, "operation": "cut", "name": "Pockets"}));
    let producer = id(&s, "Pockets");
    run(&mut s, "solid.chamfer", json!({"edges": [[7, 15, 6]], "distance": 1, "name": "Rim"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let rim = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Rim").unwrap();
    let names: Vec<String> = [1, 2].into_iter().map(|k| format!("F{producer}:top#[F{producer}:side:c1]|F{producer}:side:c1#{k}")).collect();
    rim["edge_names"] = json!(names);
    rim["edges"] = json!([[7, 15, 6], [13, 15, 6]]);
    rim["edge_refs"] = json!([]);
    let reopen = |saved: &Value| crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let cold = reopen(&saved);
    assert_eq!(error(&cold, "Rim"), None);
    // 40*30*10 minus two radius-3, depth-4 pockets. The inside chamfer adds
    // integral_0^1 pi*(3^2-(2+z)^2) dz = 8*pi/3 to the left floor only.
    let expected = 12000.0 - 72.0 * std::f64::consts::PI + 8.0 * std::f64::consts::PI / 3.0;
    assert!(has_volume(&cold, "Body1", expected));
    assert!(solid_at(&cold, [12.8, 15.0, 6.2]));
    assert!(!solid_at(&cold, [32.8, 15.0, 6.2]));
    for name in &names {
        let mut lone = saved.clone();
        let rim = lone["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Rim").unwrap();
        rim["edge_names"] = json!([name]);
        rim["edges"] = json!([[7, 15, 6]]);
        assert!(reselect(&reopen(&lone), "Rim").is_some());
    }
    // The other pocket is no substitute for the named cap, even at an exact rim point.
    let rim = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Rim").unwrap();
    rim["edges"] = json!([[27, 15, 6], [33, 15, 6]]);
    assert!(reselect(&reopen(&saved), "Rim").is_some());
}

/// An elliptical block (80 x 40 mm, 12 high) with its top rim rounded by `rim` ("Rim"). About 750
/// points hold the outline that is left of the top at 9 mm, 700 at 8.5 mm and 430 at 2 mm: a sketch
/// holds it in two pieces, two and one.
fn block_with_a_rounded_rim(rim: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [40, 0], "minor_radius": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 12, "name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 20, 12]], "radius": rim, "name": "Rim"}));
    s
}

/// [`block_with_a_rounded_rim`] with a 5 mm boss on that outline ("T", "Boss").
fn boss_on_a_rounded_block(rim: f64) -> Session {
    let mut s = block_with_a_rounded_rim(rim);
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 12]}, "name": "T"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "T", "distance": 5, "operation": "join", "name": "Boss"}));
    s
}

/// [`boss_on_a_rounded_block`] with the boss's top rim rounded by 0.5 ("Top"), picked at one point.
fn rounded_boss(rim: f64) -> Session {
    let mut s = boss_on_a_rounded_block(rim);
    run(&mut s, "solid.fillet", json!({"edges": [[0, 20.0 - rim, 17]], "radius": 0.5, "name": "Top"}));
    s
}

fn move_rim(s: &mut Session, rim: f64) {
    run(s, "timeline.edit", json!({"feature": "Rim", "set": {"radius": rim}}));
}

/// The middle of each edge between a wall of the boss and its top, by the edge's name.
fn boss_rim(s: &mut Session) -> Vec<(String, Value)> {
    let between = |name: &str| name.starts_with("F5:side:") && name.contains("|F5:top");
    let edges = run(s, "model.edges", json!({"body": "Body1"}))["edges"].as_array().unwrap().clone();
    edges.into_iter().map(|e| (e["name"].as_str().unwrap().to_string(), e["mid"].clone())).filter(|(name, _)| between(name)).collect()
}

/// How many curves sketch `name` holds, solved.
fn curves_now(s: &Session, name: &str) -> usize {
    s.model.state().sketch(id(s, name)).unwrap().sketch.curves.len()
}

/// `s` holds what `built` does, a part made at the same sizes from the start: no feature fails, and
/// its bodies have the same faces, edges, vertices, shells and volume.
fn assert_as_built(s: &mut Session, built: &mut Session, case: &str) {
    for f in &s.doc.features {
        assert_eq!(error(s, &f.name), None, "{case}: {}", f.name);
        assert_eq!(error(built, &f.name), None, "premise: {case}: {}", f.name);
    }
    let measured = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().clone();
    let (is, want) = (measured(s), measured(built));
    assert_eq!(is.len(), want.len(), "{case}");
    for (is, want) in is.iter().zip(&want) {
        assert_eq!(is["kernel"], want["kernel"], "{case}: {:?}", names(s, "Body1"));
        assert_eq!((&is["closed"], &want["closed"]), (&json!(true), &json!(true)), "{case}");
        let (is, want) = (is["volume_mm3"].as_f64().unwrap(), want["volume_mm3"].as_f64().unwrap());
        assert!((is - want).abs() < 1e-6 * want, "{case}: {is} mm³, {want} mm³ when built so");
    }
}

/// #26530: the outline an earlier round leaves on a face is one edge of the model, but a sketch holds
/// a curve of at most 500 points, so it projects as one or more pieces. Another radius moves the
/// outline and the sketch lays its pieces out anew, as many as before or not. A round on the rim of
/// the walls made from them keeps its edge: the walls are still those of the one projected edge.
#[test]
fn a_round_on_walls_from_a_projected_rim_keeps_its_edge_when_the_rim_moves() {
    for (from, to, pieces) in [(9.0, 2.0, (2, 1)), (9.0, 8.5, (2, 2)), (2.0, 9.0, (1, 2))] {
        let case = format!("{from} mm to {to} mm");
        let mut s = rounded_boss(from);
        assert_eq!(curves_now(&s, "T"), pieces.0, "premise: {case}");
        move_rim(&mut s, to);
        assert_eq!(curves_now(&s, "T"), pieces.1, "premise: {case}");
        assert_as_built(&mut s, &mut rounded_boss(to), &case);
    }
}

/// #26530: a sketch edited while the rim it projects is elsewhere stores the new pieces of the
/// outline. The round picked on the old ones keeps its edge then too, after the design was saved and
/// opened, when the rim moves again, and when the projection is broken off.
#[test]
fn a_round_on_walls_from_a_projected_rim_keeps_its_edge_after_its_sketch_is_edited() {
    let mut s = rounded_boss(9.0);
    let held = |s: &Session| s.doc.sketch(id(s, "T")).unwrap().curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let first = held(&s);
    move_rim(&mut s, 2.0);
    assert_eq!(held(&s), first, "premise: a rebuild leaves the saved sketch as it is");
    run(&mut s, "sketch.edit", json!({"sketch": "T"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(first.iter().all(|c| !held(&s).contains(c)), "premise: the edit stores the new pieces: {first:?}, {:?}", held(&s));
    let mut s = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    s.refresh();
    assert_as_built(&mut s, &mut rounded_boss(2.0), "edited at 2 mm, opened again");
    move_rim(&mut s, 8.5);
    assert_as_built(&mut s, &mut rounded_boss(8.5), "edited at 2 mm, then 8.5 mm");
    let link = s.doc.sketch(id(&s, "T")).unwrap().links[0].id.clone();
    run(&mut s, "sketch.edit", json!({"sketch": "T"}));
    run(&mut s, "sketch.break_link", json!({"link": link}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.doc.sketch(id(&s, "T")).unwrap().links.is_empty());
    assert_as_built(&mut s, &mut rounded_boss(8.5), "projection broken off at 8.5 mm");
}

/// #26530: the same one storey up. The outline of the boss's top is named after the rounds beside it,
/// and those after the walls they round, so the names of its edges change with the walls' too. A round
/// on a second boss, built on that outline, keeps its edge.
#[test]
fn a_round_two_storeys_above_a_projected_rim_keeps_its_edge_when_the_rim_moves() {
    let two_storeys = |rim: f64| {
        let mut s = rounded_boss(rim);
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 17]}, "name": "T2"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "T2", "distance": 4, "operation": "join", "name": "Boss2"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 19.5 - rim, 21]], "radius": 0.25, "name": "Top2"}));
        s
    };
    for (from, to) in [(9.0, 2.0), (2.0, 9.0)] {
        let mut s = two_storeys(from);
        move_rim(&mut s, to);
        assert_as_built(&mut s, &mut two_storeys(to), &format!("{from} mm to {to} mm"));
    }
}

/// #26530: the outline projected as an edge of its own, not as the border of a face.
#[test]
fn a_round_on_walls_from_a_rim_projected_as_an_edge_keeps_its_edge_when_the_rim_moves() {
    let part = |rim: f64| {
        let mut s = block_with_a_rounded_rim(rim);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
        run(&mut s, "sketch.project", json!({"refs": [{"body": "Body1", "edge": [0, 20.0 - rim, 12]}]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "L", "distance": -5, "operation": "new", "name": "Foot"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 20.0 - rim, -5]], "radius": 0.5, "name": "Sole"}));
        s
    };
    for (from, to) in [(9.0, 8.5), (2.0, 9.0)] {
        let mut s = part(from);
        move_rim(&mut s, to);
        assert_as_built(&mut s, &mut part(to), &format!("{from} mm to {to} mm"));
    }
}

/// #26530: a notch through one of the two walls leaves two edges along it, while the other wall keeps
/// one. The new walls are both the lost one's, so the whole one is not it alone: the round stays on
/// all the rim that is left, as it was, not on the one edge between two whole faces.
#[test]
fn a_round_on_walls_from_a_projected_rim_keeps_all_of_a_notched_rim_when_the_rim_moves() {
    let notched = |rim: f64| {
        let mut s = boss_on_a_rounded_block(rim);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "N"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [8, -25], "p1": [12, -5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "N", "distance": 10, "start_offset": 14, "operation": "cut", "name": "Notch"}));
        // The one edge of the wall the notch left whole.
        let rim = boss_rim(&mut s);
        assert_eq!(rim.iter().filter(|(name, _)| name.contains('~')).count(), 2, "premise: {rim:?}");
        let (_, whole) = rim.into_iter().find(|(name, _)| !name.contains('~')).unwrap();
        run(&mut s, "solid.fillet", json!({"edges": [whole], "radius": 0.5, "name": "Top"}));
        s
    };
    let mut s = notched(9.0);
    move_rim(&mut s, 8.5);
    assert_as_built(&mut s, &mut notched(8.5), "9 mm to 8.5 mm");
    let said = warning(&s, "Top").unwrap_or_default();
    assert!(said.contains("now exists as 3 pieces; every piece is blended"), "{said}");
}

/// #26530: without its tangent chain a round is on the picked pieces of the rim alone. The pieces
/// laid out anew are others, and none says which part of the rim each pick was on, so the round asks
/// for its edges again and rounds nothing, whether one piece is left or two; back at the old radius
/// it is where it was.
#[test]
fn a_round_on_picked_pieces_of_a_projected_rim_asks_again_when_the_rim_moves() {
    let mut s = boss_on_a_rounded_block(9.0);
    let (picked, mids): (Vec<String>, Vec<Value>) = boss_rim(&mut s).into_iter().unzip();
    assert_eq!(picked.len(), 2, "premise: {picked:?}");
    run(&mut s, "solid.fillet", json!({"edges": mids, "radius": 0.5, "tangent_chain": false, "name": "Top"}));
    assert_as_built(&mut s, &mut rounded_boss(9.0), "premise: both pieces");
    for rim in [8.5, 2.0] {
        move_rim(&mut s, rim);
        assert_eq!(reselect(&s, "Top"), Some(picked[0].clone()), "{rim} mm");
        assert!(has_volume(&s, "Body1", volume_of(&boss_on_a_rounded_block(rim), "Body1")), "{rim} mm: nothing is rounded");
    }
    move_rim(&mut s, 9.0);
    assert_as_built(&mut s, &mut rounded_boss(9.0), "back at 9 mm");
}

/// #26530: designs the 0.75.0 release CLI saved (without their caches). In one the round was picked on
/// the outline's first pieces, and it keeps its edge when the rim moves now. In the other the rim had
/// moved from 9 to 8.5 mm, the round was lost and picked again on the new pieces, which only the
/// rebuild knows: those keep the ids they had there, so it still opens as it was saved.
#[test]
fn a_design_saved_by_0_75_0_keeps_a_round_picked_before_or_after_its_projected_rim_moved() {
    let open = |file: &str| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = crate::session();
        run(&mut s, "doc.open", json!({"path": path}));
        s.settle_recheck(true);
        s
    };
    let mut s = open("round-over-projected-rim-0.75.0.sc");
    assert_eq!(s.doc.feature(id(&s, "Top")).unwrap().edge_names, ["F5:side:s1|F5:top"]);
    // Read again, the outline can be held in another number of pieces than the release cut it in.
    assert_eq!(error(&s, "Top"), None, "opened");
    assert_eq!(s.model.state().bodies[0].body.face_count(), 4 + 2 * curves_now(&s, "T"), "{:?}", names(&s, "Body1"));
    assert!(has_volume(&s, "Body1", volume_of(&rounded_boss(9.0), "Body1")), "opened");
    move_rim(&mut s, 2.0);
    assert_as_built(&mut s, &mut rounded_boss(2.0), "opened, then 2 mm");
    let mut s = open("round-over-moved-projected-rim-0.75.0.sc");
    assert_eq!(s.doc.feature(id(&s, "Top")).unwrap().edge_names, ["F5:side:s3|F5:top"], "premise: a piece the saved sketch does not hold");
    assert_as_built(&mut s, &mut rounded_boss(8.5), "picked again, opened");
}

/// #6870, #7200: 0.23.1 and 0.24 turned each line of a full revolve into three walls (`F2:side:l2#1`
/// to `#3`), which are one face now. A sketch that projected such a wall finds the whole one, on a
/// rebuild and on a design opened with its saved model. A point off the wall finds none, and
/// neither does a body that a later feature changed.
#[test]
fn a_sketch_projected_from_a_third_of_a_revolved_wall_finds_the_whole_wall() {
    // XZ runs along -Z: a cone from radius 20 at z = 0 to 10 at z = -20.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [10, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "y", "angle": "360 deg", "name": "Cone"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rims"}));
    run(&mut s, "sketch.project", json!({"refs": [{"body": "Body1", "face": [15, 0, -10]}]}));
    run(&mut s, "sketch.finish", json!({}));
    let (cone, rims) = (id(&s, "Cone"), id(&s, "Rims"));
    let state = s.model.state();
    let expected = &state.sketch(rims).unwrap().sketch;
    assert_eq!(expected.link_curves("j1").len(), 2, "the two rims");
    let wall = expected.links[0].face_name.clone().unwrap();
    assert!(wall.starts_with(&format!("F{cone}:side:l")) && !wall.contains('#'), "{wall}");
    let saved = |at: Vec3, rounded: bool| {
        let mut source = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        if rounded {
            run(&mut source, "solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 1, "name": "Round"}));
        }
        let mut doc: Value = serde_json::from_str(&source.doc.to_json()).unwrap();
        let features = doc["features"].as_array_mut().unwrap();
        // The rounded cone's sketch comes after the round.
        let at_end = features.iter().position(|f| f["name"] == "Rims").unwrap();
        let mut sketch = features.remove(at_end);
        let link = &mut sketch["sketch"]["links"][0];
        link["face_name"] = json!(format!("{wall}#3"));
        link["source"]["at"] = json!([at.x, at.y, at.z]);
        features.push(sketch);
        solidcraft_doc::Document::from_json(&doc.to_string()).unwrap()
    };
    // As old designs hold it: a point of the wall's display mesh, 0.02 mm inside it.
    let on_the_wall = Vec3::new(-7.49, 12.96, -10.0);
    let mut cold = crate::session_new(saved(on_the_wall, false));
    assert_eq!(error(&cold, "Rims"), None);
    let same = |s: &Session| {
        let state = s.model.state();
        let now = &state.sketch(rims).unwrap().sketch;
        assert!(!now.links[0].lost);
        assert_eq!((&now.curves, &now.points), (&expected.curves, &expected.points));
    };
    same(&cold);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("cone.solidcraft");
    run(&mut cold, "file.save", json!({"path": path.to_string_lossy()}));
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    for suppressed in [true, false] {
        run(&mut opened, "timeline.suppress", json!({"feature": "Rims", "suppressed": suppressed}));
    }
    assert_eq!(error(&opened, "Rims"), None);
    same(&opened);
    for (at, rounded) in [(Vec3::new(-7.49, 12.96, 25.0), false), (on_the_wall, true)] {
        let lost = crate::session_new(saved(at, rounded));
        assert!(error(&lost, "Rims").is_some_and(|e| e.contains("is lost")), "{at:?}, rounded: {rounded}");
    }
}

/// #6870: `revolved-wall-lost-0.77.0.sc`, saved by the SolidCraft 0.77.0 release: a drum of radius 20
/// and 15 high whose rims a sketch projected as 0.24 saved them (`F2:side:l2#3`, three arcs a rim),
/// and a 3 mm deep cut through the outline. 0.77.0 lost the wall, so its saved model holds the drum
/// uncut. Opened, the sketch has its two rims and the cut is there; saved again, it is as opened.
#[test]
fn a_design_saved_while_its_revolved_wall_was_lost_opens_with_its_cut() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/revolved-wall-lost-0.77.0.sc");
    let folder = tempfile::tempdir().unwrap();
    let again = folder.path().join("again.sc");
    let volume = |height: f64| std::f64::consts::PI * 400.0 * height;
    for path in [&path, &again] {
        let mut s = crate::session();
        run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
        assert_eq!((error(&s, "Rims"), error(&s, "Cut")), (None, None), "{}", path.display());
        let state = s.model.state();
        let link = &state.sketch(id(&s, "Rims")).unwrap().sketch;
        assert!(!link.links[0].lost);
        assert_eq!(link.link_curves("j1").len(), 2, "the two rims");
        let cut = solidcraft_kernel::measure(&state.body("Body1").unwrap().body).unwrap().volume;
        assert!((cut - volume(12.0)).abs() < 1e-3, "{cut}, not {}: {}", volume(12.0), path.display());
        run(&mut s, "file.save", json!({"path": again.to_string_lossy()}));
    }
}

/// #11196: two rings on a plate, each continuing a hole of the plate, saved when a ring's hole had a
/// wall of its own. That wall is part of the plate's hole now, so the top's name lists another
/// neighbour. Both halves of the outer wall together still name the whole rim. One half alone asks
/// again, and so do picks on the other ring or on the hole's rim.
#[test]
fn a_rim_saved_as_two_halves_beside_a_hole_wall_that_merged_keeps_its_edge() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    for (x, hole, ring) in [(10, "c1", "c2"), (30, "c3", "c4")] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 15], "radius": 2, "id": hole}));
        run(&mut s, "sketch.circle.center", json!({"center": [x, 15], "radius": 4, "id": ring}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let rings = [json!({"point": [13, 15]}), json!({"point": [33, 15]})];
    let plate = json!([{"point": [1, 1]}, rings[0], rings[1]]);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": plate, "distance": 10, "name": "Plate"}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": rings, "distance": 2, "start_offset": 10, "operation": "join", "name": "Rings"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[6, 15, 12], [26, 15, 12]], "distance": 1, "name": "Rims"}));
    let of = id(&s, "Rings");
    let half = |hole: &str, ring: &str, k: usize| format!("F{of}:side:{ring}#{k}|F{of}:top#[F{of}:side:{hole},F{of}:side:{ring}]");
    let reopened = |names: &[String], picks: Value| {
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let rims = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Rims").unwrap();
        rims["edge_names"] = json!(names);
        rims["edges"] = picks;
        rims["edge_refs"] = json!([]);
        crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap())
    };
    let halves = [half("c1", "c2", 1), half("c1", "c2", 2), half("c3", "c4", 1), half("c3", "c4", 2)];
    let cold = reopened(&halves, json!([[6, 15, 12], [14, 15, 12], [26, 15, 12], [34, 15, 12]]));
    assert_eq!(error(&cold, "Rims"), None);
    // The plate less two holes of radius 2, two rings 2 mm high, and what each chamfer takes off:
    // integral_0^1 pi (4² - (3 + z)²) dz = 11 pi / 3.
    let pi = std::f64::consts::PI;
    assert!(has_volume(&cold, "Body1", 12_000.0 - 80.0 * pi + 48.0 * pi - 22.0 * pi / 3.0));
    assert!(reselect(&reopened(&halves[..1], json!([[6, 15, 12]])), "Rims").is_some());
    for elsewhere in [json!([[26, 15, 12], [34, 15, 12]]), json!([[8, 15, 12], [12, 15, 12]])] {
        assert!(reselect(&reopened(&halves[..2], elsewhere.clone()), "Rims").is_some(), "{elsewhere}");
    }
}

/// A chamfer or round saved on the edge right of a slot stays on that side. The slot moves past
/// the pick and a second slot splits the right side: the pick now lies only on the left side,
/// which the saved name's faces do not border, so the edge is asked for again.
#[test]
fn a_blend_on_one_side_of_a_slot_does_not_cross_to_the_other_when_its_side_is_split() {
    // With size 2, what each takes off per mm of edge.
    let round = 4.0 * (1.0 - std::f64::consts::PI / 4.0);
    for (command, size, per_mm) in [("solid.chamfer", "distance", 2.0), ("solid.fillet", "radius", round)] {
        let mut s = crate::session();
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
        let slot = |s: &mut Session, name: &str, x: f64, width: f64| {
            let p = json!({"length": width, "width": 30, "height": 3, "corner": [x, 0, 7], "operation": "cut", "name": name});
            run(s, "solid.box", p);
        };
        slot(&mut s, "Slot", 18.0, 4.0);
        run(&mut s, command, json!({"edges": [[25, 30, 10]], size: 2, "name": "Blend"}));
        assert_eq!(error(&s, "Blend"), None, "{command}");
        run(&mut s, "timeline.roll_to", json!({"position": 2}));
        slot(&mut s, "Second", 36.0, 2.0);
        run(&mut s, "timeline.roll_to", json!({}));
        // The pick lies on the piece between the slots, 14 mm long.
        let between = volume(&mut s);
        assert!((between - (12_000.0 - 360.0 - 180.0 - 14.0 * per_mm)).abs() < 1e-3, "{command}: {between}");
        run(&mut s, "timeline.edit", json!({"feature": "Slot", "set": {"corner": [30, 0, 7]}}));
        assert!(reselect(&s, "Blend").is_some(), "{command}: {:?}", error(&s, "Blend"));
        // The plate less the two slots: nothing is blended.
        let sharp = volume(&mut s);
        assert!((sharp - (12_000.0 - 360.0 - 180.0)).abs() < 1e-6, "{command}: {sharp}");
    }
}

/// Later cuts can leave the picked piece in the middle, beside neither the slot nor the plate's
/// end. It is still on the picked side, so it is still blended.
#[test]
fn a_blend_stays_on_a_middle_piece_that_later_cuts_leave_on_its_side() {
    let round = 4.0 * (1.0 - std::f64::consts::PI / 4.0);
    // Plate length, the slot's start, the picked x, the later cuts' starts, the picked piece's length.
    let plates: [(f64, f64, f64, &[f64], f64); 2] = [(40.0, 18.0, 30.0, &[25.0, 35.0], 8.0), (60.0, 28.0, 8.53, &[2.0, 13.0, 34.0], 9.0)];
    for (command, size, per_mm) in [("solid.chamfer", "distance", 2.0), ("solid.fillet", "radius", round)] {
        for (length, slot_x, pick, later, piece) in plates {
            let mut s = crate::session();
            run(&mut s, "solid.box", json!({"length": length, "width": 30, "height": 10, "name": "Plate"}));
            let cut = |s: &mut Session, x: f64, width: f64| {
                run(s, "solid.box", json!({"length": width, "width": 30, "height": 3, "corner": [x, 0, 7], "operation": "cut"}));
            };
            cut(&mut s, slot_x, 4.0);
            run(&mut s, command, json!({"edges": [[pick, 30, 10]], size: 2, "name": "Blend"}));
            assert_eq!(error(&s, "Blend"), None, "{command}");
            run(&mut s, "timeline.roll_to", json!({"position": 2}));
            for &x in later {
                cut(&mut s, x, 2.0);
            }
            run(&mut s, "timeline.roll_to", json!({}));
            assert_eq!(error(&s, "Blend"), None, "{command} {length}");
            let v = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
            let sharp = 300.0 * length - 360.0 - 180.0 * later.len() as f64;
            assert!((v - (sharp - piece * per_mm)).abs() < 1e-3, "{command} {length}: {v}");
        }
    }
}

/// The same when one cut feature makes every slot: the other slots' walls are not the picked
/// slot's, so a middle piece between them is still on its side.
#[test]
fn a_blend_stays_on_a_middle_piece_between_slots_of_the_same_cut() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Plate"}));
    let rectangle = |s: &mut Session, x: f64, width: f64| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [x, -5], "p1": [x + width, 35]}));
    };
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Slots"}));
    rectangle(&mut s, 18.0, 4.0);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slots", "distance": 5, "start_offset": 7, "operation": "cut", "name": "Cut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[30, 30, 10]], "distance": 2, "name": "Blend"}));
    assert_eq!(error(&s, "Blend"), None);
    run(&mut s, "sketch.edit", json!({"sketch": "Slots"}));
    rectangle(&mut s, 25.0, 2.0);
    rectangle(&mut s, 35.0, 2.0);
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(error(&s, "Blend"), None);
    let v = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v - (12_000.0 - 360.0 - 360.0 - 16.0)).abs() < 1e-3, "{v}");
}

/// A hole measured from the back edge, a plane through it, an axis along it and a coil about it
/// use only the edge's line, which every piece lies on: they keep finding it where a chamfer is asked again.
#[test]
fn a_hole_and_a_plane_keep_a_split_edge_that_moved_past_their_pick() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10, "name": "Plate"}));
    let slot = |s: &mut Session, name: &str, x: f64, width: f64| {
        let p = json!({"length": width, "width": 30, "height": 3, "corner": [x, 0, 7], "operation": "cut", "name": name});
        run(s, "solid.box", p);
    };
    slot(&mut s, "Slot", 18.0, 4.0);
    let edge = json!({"edge": [25, 30, 10]});
    let references = json!([{"edge": [25, 30, 10], "distance": 6}]);
    run(&mut s, "solid.hole", json!({"position": [25, 24, 10], "diameter": 4, "depth": 4, "references": references, "name": "H"}));
    run(&mut s, "construct.plane.axis_point", json!({"axis": edge, "point": {"point": [0, 0, 0]}, "name": "Through"}));
    run(&mut s, "construct.axis.edge", json!({"edge": edge, "name": "Along"}));
    let coil = json!({"axis": edge, "diameter": 6, "section_size": 0.5, "revolutions": 1, "pitch": 4, "operation": "new", "body_name": "Coil", "name": "Spring"});
    run(&mut s, "solid.coil", coil);
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    slot(&mut s, "Second", 36.0, 2.0);
    run(&mut s, "timeline.roll_to", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "Slot", "set": {"corner": [30, 0, 7]}}));
    for name in ["H", "Through", "Along", "Spring"] {
        assert_eq!(error(&s, name), None, "{name}");
    }
    // The hole stays 6 mm from the back edge: the slots and a 4 mm bore 4 mm deep.
    let measured = run(&mut s, "inspect.measure", json!({}));
    let body = |name: &str| measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap().clone();
    let spring = body("Coil");
    assert!((spring["volume_mm3"].as_f64().unwrap() - 3.7011).abs() < 1e-3, "{spring}");
    let v = measured["total"]["volume_mm3"].as_f64().unwrap() - spring["volume_mm3"].as_f64().unwrap();
    let bore = std::f64::consts::PI * 4.0 * 4.0;
    assert!((v - (18_000.0 - 360.0 - 180.0 - bore)).abs() < 1e-3, "{v}");
    assert!(!solid_at(&s, [25.0, 24.0, 8.0]), "the hole is where it was");
}

/// The same for a coil about the edge of a moved component, saved as that placement's edge.
#[test]
fn a_coil_keeps_a_moved_components_split_edge_that_moved_past_its_pick() {
    let mut s = crate::session();
    let component = run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10, "name": "Plate"}));
    let slot = |s: &mut Session, name: &str, x: f64, width: f64| {
        let p = json!({"length": width, "width": 30, "height": 3, "corner": [x, 0, 7], "operation": "cut", "name": name});
        run(s, "solid.box", p);
    };
    slot(&mut s, "Slot", 18.0, 4.0);
    let split_at = s.doc.features.len();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let occurrence = s.doc.occurrence_of(component).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 100]}));
    let coil = json!({"axis": {"edge": [25, 30, 110]}, "diameter": 6, "section_size": 0.5, "revolutions": 1, "pitch": 4, "name": "Spring"});
    run(&mut s, "solid.coil", coil);
    let saved = serde_json::to_value(&s.doc.find_feature("Spring").unwrap().kind).unwrap();
    assert_eq!(saved["axis_ref"]["geo"]["type"], "placed_edge", "{saved}");
    run(&mut s, "timeline.roll_to", json!({"position": split_at}));
    run(&mut s, "component.activate", json!({"component": component}));
    // The component has moved up by 100, and the cut is placed where it is now.
    let second = json!({"length": 2, "width": 30, "height": 3, "corner": [36, 0, 107], "operation": "cut", "name": "Second"});
    run(&mut s, "solid.box", second);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "timeline.roll_to", json!({}));
    run(&mut s, "timeline.edit", json!({"feature": "Slot", "set": {"corner": [30, 0, 7]}}));
    assert_eq!(error(&s, "Spring"), None);
    let plate = run(&mut s, "inspect.measure", json!({}))["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == "Body1")
        .and_then(|b| b["volume_mm3"].as_f64())
        .unwrap();
    assert!((plate - (18_000.0 - 360.0 - 180.0)).abs() < 1e-3, "{plate}");
}

/// Sketch `name` of a spline along x, at y 12 over each of `humps` and at y -8 elsewhere, closed
/// behind y 40: cut from a plate that starts at y 0, it leaves a hump of the plate at each of them.
fn wavy_sketch(s: &mut Session, name: &str, humps: &[i64]) {
    let points: Vec<[i64; 2]> = (-1..=13).map(|k| [10 * k, if humps.contains(&(10 * k)) { 12 } else { -8 }]).collect();
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.spline.fit_point", json!({"sketch": name, "points": points}));
    run(s, "sketch.line", json!({"sketch": name, "points": [[130, -8], [130, 60], [-10, 60], [-10, -8]]}));
    run(s, "sketch.finish", json!({}));
}

/// A plate cut by the wavy pocket of `before`, with `blend` (its command and size) on the front edge
/// of the humps `picked`, then the pocket cut by the sketch of `after` instead.
fn wavy_pocket(before: &[i64], after: &[i64], blend: (&str, Value), picked: &[i64]) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 120, "width": 40, "height": 10, "body_name": "Part"}));
    wavy_sketch(&mut s, "Before", before);
    wavy_sketch(&mut s, "After", after);
    let cut = |sketch: &str| json!({"sketch": sketch, "distance": 5, "start_offset": 7, "operation": "cut"});
    let mut first = cut("Before");
    first["name"] = json!("Pocket");
    run(&mut s, "solid.extrude", first);
    let mut params = blend.1;
    params["edges"] = json!(picked.iter().map(|x| [*x, 0, 10]).collect::<Vec<_>>());
    params["body"] = json!("Part");
    params["name"] = json!("Blend");
    run(&mut s, blend.0, params);
    assert_eq!((error(&s, "Blend"), warning(&s, "Blend")), (None, None));
    run(&mut s, "timeline.redefine", json!({"feature": "Pocket", "command": "solid.extrude", "params": cut("After")}));
    s
}

/// Which of the humps at `humps` have their front edge taken off by a blend of 1 mm: a corner
/// 0.05 mm inside the plate's front and top is gone there.
fn blended_humps(s: &Session, humps: &[i64]) -> Vec<i64> {
    humps.iter().copied().filter(|x| !solid_at(s, [*x as f64, 0.05, 9.95])).collect()
}

/// #45115: the humps a wavy pocket leaves are told apart only by a number along them. A hump more
/// before the picked one shifts the numbers: the fillet stays where it was picked while the part
/// keeps its size, and its name finds the hump before. It says so at once, and at every rebuild,
/// until the edge is picked again.
#[test]
fn a_blend_whose_name_finds_another_edge_than_its_pick_says_so() {
    for (command, size, word) in [("solid.fillet", json!({"radius": 1}), "fillet"), ("solid.chamfer", json!({"distance": 1}), "chamfer")] {
        let mut s = wavy_pocket(&[40, 70], &[10, 40, 70], (command, size.clone()), &[40]);
        assert_eq!((error(&s, "Blend"), blended_humps(&s, &[10, 40, 70])), (None, vec![40]), "{word}");
        let says = warning(&s, "Blend").unwrap_or_default();
        assert_eq!(
            says,
            format!(
                "This {word} is at the place where its edge was picked, but the edge's saved name {NAME_FINDS_ANOTHER_EDGE} Edit the {word} and pick the edge again."
            )
        );
        let opened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(warning(&opened, "Blend").as_deref(), Some(says.as_str()), "{word}");
        // Picked again, it has the name the edge has now.
        let mut again = size;
        (again["edges"], again["body"]) = (json!([[40, 0, 10]]), json!("Part"));
        run(&mut s, "timeline.redefine", json!({"feature": "Blend", "command": command, "params": again}));
        assert_eq!((error(&s, "Blend"), warning(&s, "Blend"), blended_humps(&s, &[10, 40, 70])), (None, None, vec![40]), "{word}");
    }
}

/// The same pocket with a hump less before the picked one, the last of them: no edge has its number
/// now, so only the pick finds it.
#[test]
fn a_blend_whose_name_finds_no_edge_says_that_only_its_pick_does() {
    for (command, size, word) in [("solid.fillet", json!({"radius": 1}), "fillet"), ("solid.chamfer", json!({"distance": 1}), "chamfer")] {
        let s = wavy_pocket(&[10, 40, 70], &[40, 70], (command, size), &[70]);
        assert_eq!((error(&s, "Blend"), blended_humps(&s, &[40, 70])), (None, vec![70]), "{word}");
        assert_eq!(
            warning(&s, "Blend").unwrap_or_default(),
            format!(
                "The edge of this {word} is found only by the place where it was picked: {NAME_FINDS_NO_EDGE}{word} can fail. Edit the {word} and pick the edge again."
            )
        );
    }
}

/// A hump more after the picked one leaves its number, and so the fillet says nothing. Neither does
/// a fillet on every hump whose names only trade edges among themselves: it takes the same edges by
/// its names as by its picks, unless each has a radius of its own.
#[test]
fn a_blend_whose_names_find_the_edges_it_takes_says_nothing() {
    let s = wavy_pocket(&[10, 40], &[10, 40, 70], ("solid.fillet", json!({"radius": 1})), &[40]);
    assert_eq!((error(&s, "Blend"), warning(&s, "Blend"), blended_humps(&s, &[10, 40, 70])), (None, None, vec![40]));

    for (size, says) in [(json!({"radius": 1}), false), (json!({"radius": 1, "edge_radii": [1, 1.5], "tangent_chain": false}), true)] {
        let s = wavy_pocket(&[40, 70], &[40, 70], ("solid.fillet", size), &[40, 70]);
        let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let blend = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Blend").expect("the fillet");
        let names = blend["edge_names"].as_array_mut().unwrap();
        assert_eq!(names.len(), 2);
        names.swap(0, 1);
        let traded = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
        assert_eq!((error(&traded, "Blend"), blended_humps(&traded, &[40, 70])), (None, vec![40, 70]));
        assert_eq!(warning(&traded, "Blend").unwrap_or_default().contains(NAME_FINDS_ANOTHER_EDGE), says, "{:?}", warning(&traded, "Blend"));
    }
}

/// The corners of a box of `length` by 40 by 18, and its edges by their two corners.
fn wire_box(length: f64) -> ([[f64; 3]; 8], [(usize, usize); 12]) {
    let (l, w, h) = (length, 40.0, 18.0);
    let corners = [[0.0, 0.0, 0.0], [l, 0.0, 0.0], [l, w, 0.0], [0.0, w, 0.0], [0.0, 0.0, h], [l, 0.0, h], [l, w, h], [0.0, w, h]];
    (corners, [(0, 1), (0, 3), (0, 4), (1, 2), (1, 5), (2, 3), (2, 6), (3, 7), (4, 5), (4, 7), (5, 6), (6, 7)])
}

/// #45098: the faces of a stitched Patch are told apart only by numbers, which go with the sketch's
/// lines. The sketch of a square box turned a quarter turn in its own place takes them along: the
/// box is as large as before, the fillet stays at its pick, and its name finds the turned edge. It
/// says so. The same turn of an oblong box changes the part's size; the fillet goes by its name with
/// the turned edge, and has nothing to say.
#[test]
fn a_fillet_on_a_stitched_patch_says_that_its_name_turned_away() {
    for (length, says) in [(40.0, true), (60.0, false)] {
        let (corners, edges) = wire_box(length);
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Wires"}));
        run(&mut s, "sketch.options", json!({"sketch": "Wires", "sketch_3d": true}));
        for (a, b) in edges {
            run(&mut s, "sketch.line3d", json!({"points": [corners[a], corners[b]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "Wires", "profiles_3d": [0, 1, 2, 3, 4, 5], "body_name": "Facet"}));
        let facets: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(facets.len(), 6);
        run(&mut s, "surface.stitch", json!({"bodies": facets}));
        run(&mut s, "solid.fillet", json!({"edges": [[length / 2.0, 0, 0]], "radius": 2, "name": "Round"}));
        assert_eq!((error(&s, "Round"), warning(&s, "Round")), (None, None), "{length}");

        let wires: Vec<Value> = {
            let doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
            let sketch = doc["features"].as_array().unwrap().iter().find(|f| f["name"] == "Wires").unwrap()["sketch"].clone();
            sketch["wires"].as_array().unwrap().iter().map(|w| w["id"].clone()).collect()
        };
        assert_eq!(wires.len(), 12);
        let turned = |c: [f64; 3]| [length / 2.0 - (c[1] - 20.0), 20.0 + (c[0] - length / 2.0), c[2]];
        run(&mut s, "sketch.edit", json!({"sketch": "Wires"}));
        // First out of the way, so that no end moves onto another line's.
        for away in [300.0, 0.0] {
            for (wire, (a, b)) in wires.iter().zip(edges) {
                for (index, corner) in [a, b].into_iter().enumerate() {
                    let to = turned(corners[corner]).map(|v| v + away);
                    run(&mut s, "sketch.move3d", json!({"wire": wire, "index": index, "to": to}));
                }
            }
        }
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(error(&s, "Round"), None, "{length}");
        assert_eq!(warning(&s, "Round").unwrap_or_default().contains(NAME_FINDS_ANOTHER_EDGE), says, "{length}: {:?}", warning(&s, "Round"));
    }
}

/// A saved name of a whole face finds the pieces it was split into since, on a copy as on the body it
/// was copied from (#25455). A slot made longer cuts the top in two: the edge at the end stays one
/// edge and keeps its round. The edge across the slot is two edges then, and asks for a new pick.
#[test]
fn a_round_on_a_copy_keeps_its_edge_when_a_longer_slot_splits_the_top_as_on_the_original() {
    let quarter = (1.0 - std::f64::consts::FRAC_PI_4) * 20.0;
    for (copy, x) in [(false, 0.0), (true, 60.0)] {
        for (edge, want) in [([x, 10.0, 10.0], Some(7520.0 - quarter)), ([x + 5.0, 20.0, 10.0], None)] {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "len", "expression": "12 mm"}));
            run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
            if copy {
                run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [60, 0, 0], "copy": true, "body_names": ["Copy"]}));
            }
            let body = if copy { "Copy" } else { "Block" };
            let slot = json!({"corner": [x + 15.0, 0, 6], "length": 6, "width": "len", "height": 10, "operation": "cut", "targets": [body]});
            run(&mut s, "solid.box", slot);
            run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": 1, "name": "Round"}));
            run(&mut s, "parameters.change", json!({"name": "len", "expression": "20 mm"}));
            match want {
                Some(want) => {
                    assert_eq!(error(&s, "Round"), None, "copy: {copy}");
                    assert!(has_volume(&s, body, want), "copy: {copy}, {} {want}", volume_of(&s, body));
                }
                None => assert!(reselect(&s, "Round").is_some(), "copy: {copy}, {:?}", error(&s, "Round")),
            }
        }
    }
}

/// A ring whose outer wall is drawn as two lines, `outer` above and `lowOuter` below by the parameter
/// `below`, which the round at a boss makes one face. That face is named after either half, by its
/// size. A hole through both sides of the ring names its pieces after the walls beside them, and a
/// round on its rim keeps its edge when the wall takes the other half's name (#25455). A slot under
/// the hole, made longer than it, cuts the rim in two: the round then asks for its edge again.
#[test]
fn a_round_on_a_hole_keeps_its_edge_when_the_merged_wall_beside_it_takes_its_other_name() {
    let ring = |below: &str| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "below", "expression": below}));
        run(&mut s, "parameters.add", json!({"name": "slot", "expression": "2 mm"}));
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Section"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0]], "ids": ["mid"], "construction": true}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "mid.start", "b": "origin"}));
        run(&mut s, "sketch.line", json!({"points": [[44, 0], [44, 30]], "ids": ["inner"]}));
        run(&mut s, "sketch.line", json!({"points": ["inner.end", [50, 30]], "ids": ["top"]}));
        run(&mut s, "sketch.line", json!({"points": ["top.end", "mid.end"], "ids": ["outer"]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "inner.start", "b": "mid"}));
        run(&mut s, "sketch.line", json!({"points": ["mid.end", [50, -30]], "ids": ["lowOuter"]}));
        run(&mut s, "sketch.line", json!({"points": ["lowOuter.end", [44, -30]], "ids": ["bottom"]}));
        run(&mut s, "sketch.line", json!({"points": ["bottom.end", "inner.start"], "ids": ["lowInner"]}));
        for line in ["mid", "top", "bottom"] {
            run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": "horizontal"}));
        }
        for line in ["inner", "outer", "lowOuter", "lowInner"] {
            run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": "vertical"}));
        }
        for (point, value, kind) in [
            ("outer.start", "50 mm", "horizontal"),
            ("inner.start", "44 mm", "horizontal"),
            ("top.start", "30 mm", "vertical"),
            ("bottom.start", "below", "vertical"),
        ] {
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", point], "value": value, "type": kind}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Section", "axis": "Z", "operation": "new", "body_name": "Ring"}));
        run(&mut s, "solid.box", json!({"corner": [47, -9, -30], "length": 11, "width": 18, "height": 60, "operation": "join"}));
        let foot = (50.0f64 * 50.0 - 9.0 * 9.0).sqrt();
        run(&mut s, "solid.fillet", json!({"edges": [[foot, 9, 8], [foot, -9, 8]], "radius": 2}));
        let slot = json!({"corner": [-60, -0.5, "-slot"], "length": 20, "width": 1, "height": "2*slot", "operation": "cut"});
        run(&mut s, "solid.box", slot);
        // The rim starts and ends at the point picked on it, where its circle does.
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Hole", "direction": "symmetric", "distance": 140, "operation": "cut"}));
        run(&mut s, "solid.fillet", json!({"edges": [[-(50.0f64 * 50.0 - 9.0).sqrt(), 3, 0]], "radius": 1, "name": "Rim"}));
        s
    };
    let wall = |s: &Session| s.doc.find_feature("Rim").unwrap().edge_names[0].clone();
    let (upper, lower) = (wall(&ring("30 mm")), wall(&ring("31 mm")));
    assert_ne!(upper, lower, "the wall is named after its larger half");
    for (from, to) in [("30 mm", "31 mm"), ("30 mm", "40 mm"), ("31 mm", "29 mm")] {
        let mut s = ring(from);
        run(&mut s, "parameters.change", json!({"name": "below", "expression": to}));
        assert_eq!(error(&s, "Rim"), None, "{from} to {to}");
        let want = volume_of(&ring(to), "Ring");
        assert!(has_volume(&s, "Ring", want), "{from} to {to}: {} {want}", volume_of(&s, "Ring"));
        run(&mut s, "parameters.change", json!({"name": "slot", "expression": "5 mm"}));
        assert!(reselect(&s, "Rim").is_some(), "{from} to {to}: {:?}", error(&s, "Rim"));
    }
}
