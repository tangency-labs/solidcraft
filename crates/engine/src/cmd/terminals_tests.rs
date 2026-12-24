//! `inspect.terminals` on a board built the way a user builds one: three pads, three square pins
//! and two round pins standing out of it, a pocket and two holes cut into it, every dimension
//! exact.
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 40 x 30 board 1.6 thick: pads 2.5 x 1.5, 0.1 high; a header 12 x 6 x 6 with three pins
/// 0.64 square standing 4 above it; two round pins of diameter 1, 5 high; a pocket 3 x 3, 1
/// deep; a 3.2 mm hole and a 6 mm hole through.
fn board() -> Session {
    let mut s = Session::default();
    let join = |corner: [f64; 3], size: [f64; 3]| json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "join", "targets": ["Board"]});
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 1.6, "body_name": "Board"}));
    run(&mut s, "solid.box", join([20.0, 15.0, 1.6], [12.0, 6.0, 6.0]));
    for i in 0..3 {
        run(&mut s, "solid.box", join([4.0 + 4.0 * f64::from(i), 4.0, 1.6], [2.5, 1.5, 0.1]));
        run(&mut s, "solid.box", join([22.68 + 2.54 * f64::from(i), 17.68, 7.6], [0.64, 0.64, 4.0]));
    }
    for i in 0..2 {
        run(&mut s, "solid.cylinder", json!({"base": [8 + 6 * i, 22, 1.6], "radius": 0.5, "height": 5, "operation": "join", "targets": ["Board"]}));
    }
    run(&mut s, "solid.box", json!({"corner": [33, 4, 0.6], "length": 3, "width": 3, "height": 1.1, "operation": "cut", "targets": ["Board"]}));
    for (x, r) in [(3.0, 1.6), (36.0, 3.0)] {
        run(&mut s, "solid.cylinder", json!({"base": [x, 26, -1], "radius": r, "height": 4, "operation": "cut", "targets": ["Board"]}));
    }
    s
}

fn near(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() < 1e-6)
}

/// #32651: the pads' tops, the square pins' and round pins' ends are tips, the pocket's floor is
/// a floor, the round pins are pins and the 3.2 mm hole a socket; the 6 mm hole is wider than
/// the default 5 mm, and the board's and header's own faces are not terminals.
#[test]
fn a_board_lists_its_pads_pins_and_sockets() {
    let mut s = board();
    let r = run(&mut s, "inspect.terminals", json!({}));
    let b = &r["bodies"][0];
    assert_eq!(b["body"], "Board", "{r}");
    let tips = b["tips"].as_array().unwrap();
    let areas: Vec<f64> = tips.iter().map(|t| t["area_mm2"].as_f64().unwrap()).collect();
    assert_eq!(tips.len(), 8, "3 square pin ends, 2 round pin ends, 3 pad tops: {areas:?}");
    assert!(tips[..3].iter().all(|t| near(&t["area_mm2"], 0.64 * 0.64)), "smallest first: {areas:?}");
    assert!(tips[3..5].iter().all(|t| near(&t["area_mm2"], std::f64::consts::PI * 0.25)), "{areas:?}");
    assert!(tips[5..].iter().all(|t| near(&t["area_mm2"], 3.75) && near(&t["center"][2], 1.7)), "{r}");
    assert!(tips.iter().all(|t| near(&t["normal"][2], 1.0)), "all face up: {r}");
    // Each pad is listed at its centre: corner (4, 8 or 12, 4) plus half of 2.5 x 1.5.
    for x in [5.25, 9.25, 13.25] {
        assert!(tips[5..].iter().any(|t| near(&t["center"][0], x) && near(&t["center"][1], 4.75)), "pad at {x}: {r}");
    }
    assert!(tips[5..].iter().all(|t| near(&t["point_inside"][2], 1.7)), "{r}");
    let floors = b["floors"].as_array().unwrap();
    assert_eq!(floors.len(), 1, "{r}");
    assert!(near(&floors[0]["center"][0], 34.5) && near(&floors[0]["center"][1], 5.5), "the pocket's middle: {r}");
    assert!(near(&floors[0]["area_mm2"], 9.0) && near(&floors[0]["center"][2], 0.6), "{r}");
    let pins = b["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 2, "{r}");
    assert!(pins.iter().all(|p| near(&p["radius_mm"], 0.5) && near(&p["length_mm"], 5.0)), "{r}");
    let sockets = b["sockets"].as_array().unwrap();
    assert_eq!(sockets.len(), 1, "the 6 mm hole is wider than 5 mm: {r}");
    assert!(near(&sockets[0]["radius_mm"], 1.6), "{r}");
    assert!(r["unchecked"].as_array().unwrap().is_empty(), "{r}");

    // Wider limits take the 6 mm hole; a smaller area leaves only the pin ends.
    let r = run(&mut s, "inspect.terminals", json!({"max_diameter": 10}));
    assert_eq!(r["bodies"][0]["sockets"].as_array().map(Vec::len), Some(2), "{r}");
    let r = run(&mut s, "inspect.terminals", json!({"max_area": 1}));
    assert_eq!(r["bodies"][0]["tips"].as_array().map(Vec::len), Some(5), "{r}");
    assert_eq!(r["bodies"][0]["floors"].as_array().map(Vec::len), Some(0), "{r}");
}

/// Only the bodies named are read; a body with nothing to list is left out; bad calls are refused.
#[test]
fn terminals_reads_the_bodies_named_and_refuses_bad_calls() {
    let mut s = board();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 40, "width": 40, "height": 40, "operation": "new", "body_name": "Big"}));
    let r = run(&mut s, "inspect.terminals", json!({"bodies": ["Big"]}));
    assert_eq!(r["bodies"], json!([]), "a block's faces are larger than the limit: {r}");
    let r = run(&mut s, "inspect.terminals", json!({}));
    assert_eq!(r["bodies"].as_array().map(Vec::len), Some(1), "{r}");
    let before = s.doc.clone();
    for (params, says) in [
        (json!({"bodies": ["Nope"]}), "Nope"),
        (json!({"max_area": 0}), "max_area"),
        (json!({"max_area": -1}), "max_area"),
        (json!({"max_diameter": 0}), "max_diameter"),
        (json!({"max_diameter": "5"}), "max_diameter"),
    ] {
        let e = s.execute("inspect.terminals", &params).expect_err(&params.to_string()).to_string();
        assert!(e.contains(says), "{params}: {e}");
    }
    assert_eq!(s.doc, before);
}

/// A surface body is no solid: an open tube of diameter 3 would read as a round band within the
/// 5 mm limit, so by default only the solid bodies are read; named, it is read as it is.
#[test]
fn terminals_reads_surface_bodies_only_when_named() {
    let mut s = board();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tube sketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 1.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Tube sketch", "distance": 3, "body_name": "Tube"}));
    assert!(s.model.state().body("Tube").is_some_and(|b| b.body.is_surface()));
    let r = run(&mut s, "inspect.terminals", json!({}));
    let names: Vec<&Value> = r["bodies"].as_array().unwrap().iter().map(|b| &b["body"]).collect();
    assert_eq!(names, [&json!("Board")], "{r}");
    assert!(r["unchecked"].as_array().unwrap().is_empty(), "{r}");
    run(&mut s, "inspect.terminals", json!({"bodies": ["Tube"]}));
}
