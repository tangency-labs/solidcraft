//! #45358: the piece of a Split Body picked by a point stays the picked one when a size changes and the
//! point then lies in another piece.
//!
//! The bar is 100 x 30 x 10 mm, split at x = C: 300 C mm³ to the left, 300 (100 - C) mm³ to the right. The
//! fork is W wide and has a gap of 4 mm in the middle: a prong cut off 10 mm long and 10 mm thick has
//! 100 (W / 2 - 2) mm³.

use super::*;

/// The bodies by name: volume, least x and least z.
fn bodies(s: &Session) -> Vec<(String, [f64; 3])> {
    let of = |b: &solidcraft_doc::ModelBody| {
        let m = b.measure().unwrap();
        (b.name.clone(), [m.volume, m.bbox.min.x, m.bbox.min.z])
    };
    let mut all: Vec<_> = s.model.state().bodies.iter().map(of).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

#[track_caller]
fn has(s: &Session, when: &str, want: &[(&str, [f64; 3])]) {
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{when}: {failed:?}");
    let got = bodies(s);
    let same = got.len() == want.len()
        && got.iter().zip(want).all(|((name, is), (called, want))| name == called && is.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6));
    assert!(same, "{when}: {got:?}, not {want:?}");
}

/// The design read back from its text, evaluated from nothing.
fn from_text(s: &Session) -> Session {
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    fresh.refresh();
    fresh
}

fn plane(x: Value, side: i32) -> Value {
    json!({"origin": [x, 0, 0], "normal": [side, 0, 0]})
}

/// The bar split at x = 30, `Bar` picked at `at` and lifted by 50 mm.
fn bar(at: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "C", "expression": "30 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 30, "height": 10, "body_name": "Bar", "name": "Box"}));
    run(&mut s, "solid.split_body", json!({"body": "Bar", "plane": plane(json!("C"), 1), "keep_name_at": at, "name": "Split"}));
    run(&mut s, "solid.move", json!({"bodies": ["Bar"], "translate": [0, 0, 50], "name": "Lift"}));
    s
}

fn right_lifted(c: f64) -> [(&'static str, [f64; 3]); 2] {
    [("Bar", [300.0 * (100.0 - c), c, 50.0]), ("Bar (1)", [300.0 * c, 0.0, 0.0])]
}

fn left_lifted(c: f64) -> [(&'static str, [f64; 3]); 2] {
    [("Bar", [300.0 * c, 0.0, 50.0]), ("Bar (1)", [300.0 * (100.0 - c), c, 0.0])]
}

fn set(s: &mut Session, name: &str, mm: f64) {
    run(s, "parameters.change", json!({"name": name, "expression": format!("{mm} mm")}));
}

/// The fork of width W = 40 with its right prong kept, picked at x = 32.
fn fork() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
    let gap = json!({"corner": ["W/2-2", -5, -5], "length": 4, "width": 25, "height": 40, "operation": "cut", "targets": ["Fork"], "name": "Gap"});
    run(&mut s, "solid.box", gap);
    let across = json!([{"origin": [0, 10, 0], "normal": [0, 1, 0]}]);
    let kept = json!({"sides": [false], "at": [32, 5, 5]});
    run(&mut s, "solid.split_body", json!({"body": "Fork", "trim_planes": across, "trim_piece": kept, "name": "Split"}));
    s
}

fn right_prong(w: f64) -> [(&'static str, [f64; 3]); 1] {
    [("Fork", [100.0 * (w / 2.0 - 2.0), w / 2.0 + 2.0, 0.0])]
}

/// The issue's two scripts, up and down again, each step also read back from the design's text alone, and
/// changed from there.
#[test]
fn a_picked_piece_stays_picked_when_the_point_lies_in_another_one() {
    let mut s = bar(json!([60, 15, 5]));
    has(&s, "made", &right_lifted(30.0));
    for c in [50.0, 70.0, 95.0, 30.0, 70.0, 30.0] {
        set(&mut s, "C", c);
        has(&s, &format!("C = {c}"), &right_lifted(c));
        let mut fresh = from_text(&s);
        has(&fresh, &format!("C = {c}, reopened"), &right_lifted(c));
        set(&mut fresh, "C", 65.0);
        has(&fresh, &format!("C = {c}, reopened, then 65"), &right_lifted(65.0));
    }
    // Picked on the other side of the plane.
    let mut s = bar(json!([20, 15, 5]));
    for c in [10.0, 30.0] {
        set(&mut s, "C", c);
        has(&s, &format!("left piece, C = {c}"), &left_lifted(c));
    }
    let mut s = fork();
    has(&s, "made", &right_prong(40.0));
    // At W = 64 the point is in the gap, at W = 80 in the other prong.
    for w in [60.0, 64.0, 80.0, 40.0, 80.0] {
        set(&mut s, "W", w);
        has(&s, &format!("W = {w}"), &right_prong(w));
        let mut fresh = from_text(&s);
        has(&fresh, &format!("W = {w}, reopened"), &right_prong(w));
        set(&mut fresh, "W", 100.0);
        has(&fresh, &format!("W = {w}, reopened, then 100"), &right_prong(100.0));
    }
}

/// A design saved by 0.78.0 has the point alone, and its file has the model. The first thing done to it is the
/// change that moves the point into the other piece.
#[test]
fn a_piece_picked_in_0_78_stays_picked_after_the_first_edit() {
    let opened = |file: &str| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        s
    };
    let mut s = opened("split-name-picked-0.78.0.sc");
    has(&s, "opened", &right_lifted(30.0));
    set(&mut s, "C", 70.0);
    has(&s, "C = 70", &right_lifted(70.0));
    run(&mut s, "edit.undo", json!({}));
    has(&s, "undone", &right_lifted(30.0));
    run(&mut s, "edit.redo", json!({}));
    has(&s, "redone", &right_lifted(70.0));
    let mut s = opened("split-piece-kept-0.78.0.sc");
    has(&s, "opened", &right_prong(40.0));
    set(&mut s, "W", 80.0);
    has(&s, "W = 80", &right_prong(80.0));
}

/// Saved by 0.78.0 with the point already in the other piece, the design opens with that piece, as it was
/// saved: nothing tells the one that was picked. Also where a pick was given to a split made without one,
/// whose record 0.78.0 left as it was.
#[test]
fn a_design_saved_with_the_other_piece_keeps_it() {
    let mut s = bar(json!([60, 15, 5]));
    set(&mut s, "C", 70.0);
    for record in [json!([]), json!([[1, "piece:0"]]), Value::Null] {
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let split = file["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Split").unwrap();
        assert_eq!(split["name_kept_by"], json!([[1, "piece:0"], [1, "picked"]]));
        if record.is_null() {
            split.as_object_mut().unwrap().remove("name_kept_by");
        } else {
            split["name_kept_by"] = record.clone();
        }
        let mut old = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
        old.refresh();
        has(&old, &format!("{record}, opened"), &left_lifted(70.0));
        set(&mut old, "C", 50.0);
        has(&old, &format!("{record}, C = 50"), &left_lifted(50.0));
    }
}

/// An edit of the split: a plane moved past the point keeps the piece, a new point picks again, and so does the
/// old one once the plane looks the other way. Without the point the largest piece gets the name.
#[test]
fn an_edit_of_the_split_picks_again_only_where_it_must() {
    let redefined = |s: &mut Session, x: i32, side: i32, at: Option<Value>| {
        let mut params = json!({"body": "Bar", "plane": plane(json!(x), side)});
        if let Some(at) = at {
            params["keep_name_at"] = at;
        }
        run(s, "timeline.redefine", json!({"feature": "Split", "command": "solid.split_body", "params": params}));
    };
    let mut s = bar(json!([60, 15, 5]));
    run(&mut s, "timeline.edit", json!({"feature": "Split", "set": {"plane.origin": [70, 0, 0]}}));
    has(&s, "timeline.edit of the plane", &right_lifted(70.0));
    run(&mut s, "timeline.edit", json!({"feature": "Split", "set": {"keep_name_at": [10, 15, 5]}}));
    has(&s, "timeline.edit of the point", &left_lifted(70.0));

    let mut s = bar(json!([60, 15, 5]));
    redefined(&mut s, 70, 1, None);
    has(&s, "plane moved", &right_lifted(70.0));
    redefined(&mut s, 40, -1, None);
    has(&s, "plane turned over", &right_lifted(40.0));
    redefined(&mut s, 40, -1, Some(json!([10, 15, 5])));
    has(&s, "picked again", &left_lifted(40.0));
    redefined(&mut s, 40, -1, Some(Value::Null));
    has(&s, "pick taken away", &right_lifted(40.0));
}

/// A copy of the split gives the name to the piece its original does, not to the one at its point.
#[test]
fn a_pasted_split_keeps_the_piece_its_original_has() {
    let mut s = bar(json!([60, 15, 5]));
    set(&mut s, "C", 70.0);
    run(&mut s, "timeline.copy", json!({"features": ["Box", "Split"]}));
    run(&mut s, "timeline.paste", json!({"translate": [0, 90, 0]}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{failed:?}");
    let pasted = s.doc.features.iter().rev().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().id;
    let state = s.model.state();
    let named: Vec<f64> = state.bodies.iter().filter(|b| b.feature == pasted).map(|b| b.measure().unwrap().volume).collect();
    assert!(named.len() == 1 && (named[0] - 9000.0).abs() < 1e-6, "{named:?}");
}
