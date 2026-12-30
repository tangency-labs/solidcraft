//! `solid.move_edge` (#15551) on blocks whose volumes after the move are worked out by hand: the
//! cross-section square to the edge is a quadrilateral with one corner moved.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

#[track_caller]
fn assert_volume(s: &mut Session, want: f64) {
    let got = volume(s);
    assert!((got - want).abs() < 1e-6, "{got} mm³, not {want}");
}

/// A block of `length` (a parameter) x 24 x 10 mm from the origin.
fn block() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "length", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "length", "width": 24, "height": 10, "body_name": "Block"}));
    s
}

/// The middle of the block's upper edge at x = 40.
const EDGE: [f64; 3] = [40.0, 12.0, 10.0];

#[test]
fn an_edge_moved_along_one_face_tilts_the_other() {
    // Up 4: the top rises from 0 to 4 over 40 mm, 40 · 24 · 4 / 2 more.
    let mut s = block();
    let made = run(&mut s, "solid.move_edge", json!({"edges": [EDGE], "translate": [0, 0, 4]}));
    assert!(made["feature"].as_u64().is_some(), "{made}");
    assert_volume(&mut s, 9600.0 + 1920.0);
    assert_eq!(s.model.state().body("Block").unwrap().body.face_count(), 6);
    // Out 5: the end face leans from 0 to 5 over 10 mm, 5 · 10 · 24 / 2 more. The part along the
    // edge changes nothing.
    let mut s = block();
    run(&mut s, "solid.move_edge", json!({"edges": [EDGE], "translate": [5, 7, 0]}));
    assert_volume(&mut s, 9600.0 + 600.0);
}

#[test]
fn an_edge_moved_out_of_both_faces_tilts_both() {
    // The section's corners (0, 0), (40, 0), (45, 14), (0, 10) enclose 505 mm².
    let mut s = block();
    run(&mut s, "solid.move_edge", json!({"edges": [EDGE], "translate": [5, 0, 4]}));
    assert_volume(&mut s, 505.0 * 24.0);
    // Inwards: (0, 0), (40, 0), (30, 5), (0, 10) enclose 250 mm².
    let mut s = block();
    run(&mut s, "solid.move_edge", json!({"edges": [EDGE], "translate": [-10, 0, -5]}));
    assert_volume(&mut s, 250.0 * 24.0);
}

#[test]
fn the_edge_follows_the_part_and_the_distance_can_be_edited() {
    let mut s = block();
    let made = run(&mut s, "solid.move_edge", json!({"edges": [EDGE], "translate": [0, 0, "length / 10"]}));
    assert_volume(&mut s, 11520.0);
    // 50 mm long: the same edge is at x = 50 and rises 5 mm.
    run(&mut s, "parameters.change", json!({"name": "length", "expression": "50 mm"}));
    assert_volume(&mut s, 50.0 * 24.0 * 12.5);
    let id = made["feature"].as_u64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"translate": ["0", "0", "2"]}}));
    assert_volume(&mut s, 50.0 * 24.0 * 11.0);
    run(&mut s, "edit.undo", json!({}));
    assert_volume(&mut s, 50.0 * 24.0 * 12.5);
}

#[test]
fn an_edge_moved_twice_and_a_saved_one_opened_again() {
    let mut s = block();
    run(&mut s, "solid.move_edge", json!({"edges": [EDGE], "translate": [0, 0, 4]}));
    // The moved edge is at z = 14; from there 5 out.
    run(&mut s, "solid.move_edge", json!({"edges": [[40, 12, 14]], "translate": [5, 0, 0]}));
    assert_volume(&mut s, 505.0 * 24.0);
    let saved = s.doc.to_json();
    let again = solidcraft_doc::Document::from_json(&saved).unwrap();
    let kinds = |d: &solidcraft_doc::Document| d.features.iter().map(|f| f.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&again), kinds(&s.doc));
}

#[test]
fn a_move_that_cannot_be_made_leaves_the_part_as_it_was() {
    let mut s = block();
    // Beside the block a rod, whose rim is no straight edge.
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "radius": 5, "height": 10, "body_name": "Rod"}));
    let before = volume(&mut s);
    for (params, why) in [
        (json!({"edges": [EDGE], "translate": [0, 6, 0]}), "not along it"),
        (json!({"edges": [EDGE], "translate": [0, 0, 0]}), "zero"),
        (json!({"edges": [EDGE], "translate": [-45, 0, 3]}), "opposite edge"),
        (json!({"edges": [[105, 0, 10]], "translate": [0, 0, 4]}), "straight edge"),
        (json!({"edges": [EDGE, [0, 12, 10]], "translate": [0, 0, 4]}), "one edge"),
        (json!({"edges": [EDGE]}), "translate"),
    ] {
        let e = s.execute("solid.move_edge", &params).unwrap_err().to_string();
        assert!(e.contains(why), "{params}: {e}");
        assert!((volume(&mut s) - before).abs() < 1e-9, "{params}");
    }
}
