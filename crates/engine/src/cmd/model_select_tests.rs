//! `model.select` (RFC #32260 PR 2) on the RFC's plate: a 100 × 60 × 8 mm box with its corner at
//! the origin, so every face's place and area is known by hand. The top face is the face whose
//! outward normal is +Z, and also the face reaching furthest along +Z (8 mm); the two queries must
//! name the same face. Ties are refused in `one` mode with every candidate named.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("model.select", &p) {
        Ok(v) => panic!("model.select {p} should refuse, gave {v}"),
        Err(e) => e.to_string(),
    }
}

fn select(s: &mut Session, p: Value) -> Vec<Value> {
    run(s, "model.select", p)["matches"].as_array().cloned().unwrap_or_default()
}

fn names(matches: &[Value]) -> Vec<String> {
    let mut n: Vec<String> = matches.iter().map(|m| m["name"].as_str().unwrap().to_string()).collect();
    n.sort();
    n
}

fn plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"name": "Blank", "body_name": "Plate", "length": 100, "width": 60, "height": 8, "corner": [0, 0, 0]}));
    s
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn top_face_by_normal_and_by_height_is_the_same_face() {
    let mut s = plate();
    let by_normal = run(&mut s, "model.select", json!({"kind": "face", "body": "Plate", "normal": [0, 0, 1], "mode": "one"}));
    assert_eq!(by_normal["count"], 1);
    let top = &by_normal["matches"][0];
    assert_eq!(top["type"], "plane");
    assert_eq!(top["normal"], json!([0.0, 0.0, 1.0]));
    assert!(near(top["area"].as_f64().unwrap(), 6000.0), "100 × 60: {top}");
    let p = top["point"].as_array().unwrap();
    assert!(near(p[2].as_f64().unwrap(), 8.0), "the pick point lies on the top: {top}");
    assert_eq!(top["made_by"], json!([{"id": top["made_by"][0]["id"], "name": "Blank"}]));

    let by_height = run(&mut s, "model.select", json!({"kind": "face", "furthest": [0, 0, 1], "mode": "one"}));
    let highest = &by_height["matches"][0];
    assert_eq!(highest["name"], top["name"], "the face facing +Z is the face reaching furthest along +Z");
    assert!(near(highest["reach"].as_f64().unwrap(), 8.0));

    // The lowest face reaches 0 along -Z; the far end face reaches 100 along +X.
    let lowest = select(&mut s, json!({"kind": "face", "furthest": [0, 0, -1]}));
    assert_eq!(lowest.len(), 1);
    assert_eq!(lowest[0]["normal"], json!([0.0, 0.0, -1.0]));
    assert!(near(lowest[0]["reach"].as_f64().unwrap(), 0.0));
    let far = select(&mut s, json!({"kind": "face", "furthest": [1, 0, 0]}));
    assert_eq!(far.len(), 1);
    assert!(near(far[0]["reach"].as_f64().unwrap(), 100.0));
    assert_eq!(far[0]["normal"], json!([1.0, 0.0, 0.0]));
}

#[test]
fn area_feature_adjacency_and_edge_filters_measure_the_plate() {
    let mut s = plate();
    let top = select(&mut s, json!({"kind": "face", "normal": [0, 0, 1]}))[0]["name"].as_str().unwrap().to_string();
    let end = select(&mut s, json!({"kind": "face", "normal": [1, 0, 0]}))[0]["name"].as_str().unwrap().to_string();

    // Top and bottom are 100 × 60 = 6000 mm²; the sides are 800 and 480 mm².
    assert_eq!(select(&mut s, json!({"kind": "face", "area": {"min": 5999, "max": 6001}})).len(), 2);
    assert_eq!(select(&mut s, json!({"kind": "face", "area": {"max": 500}})).len(), 2, "the two 60 × 8 ends");
    assert_eq!(select(&mut s, json!({"kind": "face", "feature": "Blank"})).len(), 6);
    assert!(refused(&mut s, json!({"kind": "face", "feature": "Nope"})).contains("no feature `Nope`"));

    // The top touches the four sides, not the bottom.
    let around = select(&mut s, json!({"kind": "face", "adjacent_to": [top]}));
    assert_eq!(around.len(), 4);
    assert!(around.iter().all(|f| f["normal"][2].as_f64().unwrap().abs() < 1e-9), "only side faces: {around:?}");

    // Edges: four 100 mm edges run along X; the top has four edges; one edge joins the top and
    // the +X end, 60 mm long and running along Y.
    let along_x = select(&mut s, json!({"kind": "edge", "type": "line", "axis": [1, 0, 0]}));
    assert_eq!(along_x.len(), 4);
    assert!(along_x.iter().all(|e| near(e["length"].as_f64().unwrap(), 100.0)));
    assert_eq!(select(&mut s, json!({"kind": "edge", "adjacent_to": [top]})).len(), 4);
    let between = run(&mut s, "model.select", json!({"kind": "edge", "adjacent_to": [top, end], "mode": "one"}));
    let edge = &between["matches"][0];
    assert!(near(edge["length"].as_f64().unwrap(), 60.0));
    assert!(edge["axis"][1].as_f64().unwrap().abs() > 1.0 - 1e-9, "runs along Y: {edge}");
    let p = edge["point"].as_array().unwrap();
    assert!(near(p[0].as_f64().unwrap(), 100.0) && near(p[1].as_f64().unwrap(), 30.0) && near(p[2].as_f64().unwrap(), 8.0));
    // The highest edges are the top's four.
    assert_eq!(select(&mut s, json!({"kind": "edge", "furthest": [0, 0, 1]})).len(), 4);
}

#[test]
fn slotted_top_tie_names_both_faces_and_never_picks_one() {
    let mut s = plate();
    let whole_top = select(&mut s, json!({"kind": "face", "normal": [0, 0, 1]}));
    assert_eq!(whole_top.len(), 1);
    // A slot 10 mm wide and 4 mm deep across the plate splits the top in two (a topology change).
    run(&mut s, "solid.box", json!({"name": "Slot", "length": 10, "width": 60, "height": 4, "corner": [45, 0, 4], "operation": "cut"}));
    let facing_up = select(&mut s, json!({"kind": "face", "body": "Plate", "normal": [0, 0, 1]}));
    assert_eq!(facing_up.len(), 3, "two top pieces and the slot's floor: {facing_up:?}");
    let tops = select(&mut s, json!({"kind": "face", "body": "Plate", "normal": [0, 0, 1], "furthest": [0, 0, 1]}));
    assert_eq!(tops.len(), 2, "both pieces lie at 8 mm: {tops:?}");
    let tied = names(&tops);
    assert_ne!(tied[0], tied[1], "persistent names tell the two pieces apart");
    assert!(tops.iter().all(|t| near(t["area"].as_f64().unwrap(), 45.0 * 60.0)));

    let msg = refused(&mut s, json!({"kind": "face", "body": "Plate", "normal": [0, 0, 1], "furthest": [0, 0, 1], "mode": "one"}));
    assert!(msg.contains("2 faces match"), "{msg}");
    for n in &tied {
        assert!(msg.contains(n.as_str()), "the refusal names {n}: {msg}");
    }
    // What tells them apart is in the message: where each lies.
    assert!(msg.contains("at [") && msg.contains("reach 8"), "{msg}");

    // The slot's floor is the one face facing up that a slot made.
    let floor = run(&mut s, "model.select", json!({"kind": "face", "normal": [0, 0, 1], "feature": "Slot", "mode": "one"}));
    assert!(near(floor["matches"][0]["area"].as_f64().unwrap(), 600.0), "10 × 60: {floor}");
}

#[test]
fn empty_and_wrong_queries_refuse_with_a_reason() {
    let mut s = plate();
    assert_eq!(run(&mut s, "model.select", json!({"kind": "face", "type": "sphere"}))["count"], 0);
    assert!(refused(&mut s, json!({"kind": "face", "type": "sphere", "mode": "one"})).contains("no face of any solid body matches"));
    assert!(refused(&mut s, json!({"kind": "edge", "normal": [0, 0, 1]})).contains("`normal` is for faces"));
    assert!(refused(&mut s, json!({"kind": "face", "type": "line"})).contains("a face is never `line`"));
    assert!(refused(&mut s, json!({"kind": "face", "normal": [0, 0, 0]})).contains("not zero"));
    assert!(refused(&mut s, json!({"kind": "face", "area": {"min": 10, "max": 5}})).contains("more than `max`"));
    assert!(refused(&mut s, json!({"kind": "face", "body": "Nope"})).contains("no body `Nope`"));
    assert!(refused(&mut s, json!({"kind": "face", "adjacent_to": ["F99:+z"]})).contains("no face of any solid body"));
    // Every face of the box is flat: six candidates, all named.
    let msg = refused(&mut s, json!({"kind": "face", "mode": "one"}));
    assert!(msg.contains("6 faces match"), "{msg}");
    for n in names(&select(&mut s, json!({"kind": "face"}))) {
        assert!(msg.contains(n.as_str()), "{msg}");
    }
}

#[test]
fn mirrored_part_selects_its_own_faces() {
    let mut s = plate();
    let before: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": {"origin": [0, 0, 0], "normal": [0, 0, 1]}}));
    let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| !before.contains(n)).expect("the mirror makes a body");
    // The copy spans z = -8..0: its face facing +Z is the old bottom's image, at z = 0.
    let up = run(&mut s, "model.select", json!({"kind": "face", "body": copy, "normal": [0, 0, 1], "furthest": [0, 0, 1], "mode": "one"}));
    let up = &up["matches"][0];
    assert!(near(up["reach"].as_f64().unwrap(), 0.0), "{up}");
    assert!(near(up["point"][2].as_f64().unwrap(), 0.0), "{up}");
    let low = run(&mut s, "model.select", json!({"kind": "face", "body": copy, "furthest": [0, 0, -1], "mode": "one"}));
    assert!(near(low["matches"][0]["reach"].as_f64().unwrap(), 8.0), "lowest at z = -8: {low}");
    // Over every body the highest face is still the original's top, and the copy's names are its own.
    let top = run(&mut s, "model.select", json!({"kind": "face", "furthest": [0, 0, 1], "mode": "one"}));
    assert_eq!(top["matches"][0]["body"], "Plate");
    let originals = names(&select(&mut s, json!({"kind": "face", "body": "Plate"})));
    let copies = names(&select(&mut s, json!({"kind": "face", "body": copy})));
    assert_eq!(copies.len(), 6);
    assert!(copies.iter().all(|n| !originals.contains(n)), "{copies:?} vs {originals:?}");
}

#[test]
fn renamed_body_keeps_its_face_names() {
    let mut s = plate();
    let before = names(&select(&mut s, json!({"kind": "face", "body": "Plate"})));
    let top = run(&mut s, "model.select", json!({"kind": "face", "body": "Plate", "normal": [0, 0, 1], "mode": "one"}))["matches"][0]["name"].clone();
    run(&mut s, "body.rename", json!({"body": "Plate", "name": "Slab"}));
    assert!(refused(&mut s, json!({"kind": "face", "body": "Plate"})).contains("no body `Plate`"));
    assert_eq!(names(&select(&mut s, json!({"kind": "face", "body": "Slab"}))), before);
    let again = run(&mut s, "model.select", json!({"kind": "face", "body": "Slab", "normal": [0, 0, 1], "mode": "one"}));
    assert_eq!(again["matches"][0]["name"], top);
    assert_eq!(again["matches"][0]["body"], "Slab");
}

#[test]
fn inch_display_changes_no_number() {
    let mut s = plate();
    let q = json!({"kind": "face", "area": {"min": 5999, "max": 6001}, "furthest": [0, 0, 1], "mode": "one"});
    let mm = run(&mut s, "model.select", q.clone());
    run(&mut s, "document.units", json!({"units": "in"}));
    let inch = run(&mut s, "model.select", q);
    assert_eq!(mm, inch, "numbers in and out stay mm and mm² in every display unit");
}
