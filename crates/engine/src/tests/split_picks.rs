//! #45358: the piece of a Split Body picked by a point stays the picked one when a size changes and the
//! point then lies in another piece.
//!
//! The bar is 100 x 30 x 10 mm, split at x = C: 300 C mm³ to the left, 300 (100 - C) mm³ to the right. The
//! fork is W wide and has a gap of 4 mm in the middle: a prong cut off 10 mm long and 10 mm thick has
//! 100 (W / 2 - 2) mm³.

use super::*;

/// The bodies by name: volume, least x and least z.
pub(super) fn bodies(s: &Session) -> Vec<(String, [f64; 3])> {
    let of = |b: &solidcraft_doc::ModelBody| {
        let m = b.measure().unwrap();
        (b.name.clone(), [m.volume, m.bbox.min.x, m.bbox.min.z])
    };
    let mut all: Vec<_> = s.model.state().bodies.iter().map(of).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

#[track_caller]
pub(super) fn has(s: &Session, when: &str, want: &[(&str, [f64; 3])]) {
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{when}: {failed:?}");
    let got = bodies(s);
    let same = got.len() == want.len()
        && got.iter().zip(want).all(|((name, is), (called, want))| name == called && is.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6));
    assert!(same, "{when}: {got:?}, not {want:?}");
}

/// The design read back from its text, evaluated from nothing.
pub(super) fn from_text(s: &Session) -> Session {
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    fresh.refresh();
    fresh
}

pub(super) fn plane(x: Value, side: i32) -> Value {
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

pub(super) fn set(s: &mut Session, name: &str, mm: f64) {
    run(s, "parameters.change", json!({"name": name, "expression": format!("{mm} mm")}));
}

/// The fork of width W = 40, split across its prongs with the choice `pick`.
fn fork_split(pick: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
    let gap = json!({"corner": ["W/2-2", -5, -5], "length": 4, "width": 25, "height": 40, "operation": "cut", "targets": ["Fork"], "name": "Gap"});
    run(&mut s, "solid.box", gap);
    let mut params = json!({"body": "Fork", "trim_planes": [{"origin": [0, 10, 0], "normal": [0, 1, 0]}], "name": "Split"});
    params.as_object_mut().unwrap().append(&mut pick.as_object().unwrap().clone());
    run(&mut s, "solid.split_body", params);
    s
}

/// The fork with its right prong kept, picked at x = 32.
fn fork() -> Session {
    fork_split(json!({"trim_piece": {"sides": [false], "at": [32, 5, 5]}}))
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
        assert_eq!(split["name_kept_by"], json!([[1, "picked"], [1, "piece:0"], [1, "looks:100,0,0"]]));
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
    // The piece at the point then is the picked one from there on.
    redefined(&mut s, 70, -1, None);
    has(&s, "turned plane moved", &right_lifted(70.0));
    redefined(&mut s, 40, -1, Some(json!([10, 15, 5])));
    has(&s, "picked again", &left_lifted(40.0));
    redefined(&mut s, 40, -1, Some(Value::Null));
    has(&s, "pick taken away", &right_lifted(40.0));
}

/// A split made without a pick has recorded its largest piece. Once a pick is taken away, that one has the name
/// again, as in 0.78.0, and not the piece that is the largest by then.
#[test]
fn a_pick_taken_away_leaves_the_piece_the_split_had_before_it() {
    let mut s = bar(Value::Null);
    set(&mut s, "C", 70.0);
    has(&s, "without a pick", &right_lifted(70.0));
    let pick = |s: &mut Session, at: Value| {
        run(s, "timeline.edit", json!({"feature": "Split", "set": {"keep_name_at": at}}));
    };
    for (at, want) in [(10, left_lifted(70.0)), (85, right_lifted(70.0)), (10, left_lifted(70.0))] {
        pick(&mut s, json!([at, 15, 5]));
        has(&s, &format!("picked at x = {at}"), &want);
    }
    pick(&mut s, Value::Null);
    has(&s, "pick taken away", &right_lifted(70.0));
}

/// An upright surface at x = 30 as the tool, in each of the ways a surface can cut. Its sides swap when it is turned
/// over (Reverse Normal), so nothing is recorded but for its plane, and the piece at the point keeps the name, as
/// in 0.78.0. A split without a record is not looked at before each edit.
#[test]
fn a_split_by_a_surface_turned_over_goes_by_its_point() {
    for (tool, by_plane) in
        [(json!({}), false), (json!({"tool_plane": true}), true), (json!({"tool_sheet": "faces"}), false), (json!({"tool_sheet": "body"}), false)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 30, "height": 10, "body_name": "Bar", "name": "Box"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[30, -20], [30, 50]], "ids": ["l1"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 40, "body_name": "Wall", "name": "Upright"}));
        run(&mut s, "solid.move", json!({"bodies": ["Wall"], "translate": [0, 0, -15], "name": "Down"}));
        run(&mut s, "surface.reverse_normal", json!({"body": "Wall", "name": "Reverse"}));
        run(&mut s, "timeline.suppress", json!({"feature": "Reverse", "suppressed": true}));
        let mut params = json!({"body": "Bar", "tool": {"body": "Wall", "point": [30, 5, 5]}, "keep_name_at": [60, 15, 5], "name": "Split"});
        params.as_object_mut().unwrap().append(&mut tool.as_object().unwrap().clone());
        run(&mut s, "solid.split_body", params);
        let right = |s: &Session, when: &str| {
            let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
            assert!(failed.is_empty(), "{tool}, {when}: {failed:?}");
            let named = s.model.state().bodies.iter().find(|b| b.name == "Bar").unwrap().measure().unwrap();
            assert!((named.volume - 21000.0).abs() < 1e-6 && (named.bbox.min.x - 30.0).abs() < 1e-6, "{tool}, {when}: {named:?}");
        };
        right(&s, "made");
        assert_eq!(record(&s).is_some_and(|entries| !entries.is_empty()), by_plane, "{tool}");
        for off in [false, true, false] {
            run(&mut s, "timeline.suppress", json!({"feature": "Reverse", "suppressed": off}));
            right(&s, &format!("not turned over: {off}"));
            let mut fresh = from_text(&s);
            right(&fresh, &format!("not turned over: {off}, reopened"));
            let doc = fresh.doc.clone();
            crate::cmd::split_picks::settle(&mut fresh);
            assert!(std::sync::Arc::ptr_eq(&doc, &fresh.doc) && fresh.split_picks_asked.is_empty(), "{tool}");
        }
        assert!(s.split_picks_asked.is_empty(), "{tool}");
    }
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

/// The bar of length L cut by the planes x = 30 and x = 120 at once, `Bar` picked at `at`.
pub(super) fn bar_cut_twice(l: f64, at: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": format!("{l} mm")}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "L", "width": 30, "height": 10, "body_name": "Bar", "name": "Box"}));
    let across = json!([plane(json!(30), 1), plane(json!(120), 1)]);
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": across, "keep_name_at": at, "name": "Split"}));
    s
}

/// Several planes at once: the pieces of all sides are in one list, and once the bar reaches past x = 120 its end is
/// the first of them. The picked piece is the one on its sides of the planes, whatever its place is.
#[test]
fn a_piece_picked_between_planes_stays_when_another_side_gains_one() {
    let end = |name: &'static str| (name, [9000.0, 120.0, 0.0]);
    let middle = |name: &'static str, l: f64| (name, [300.0 * (l.min(120.0) - 30.0), 30.0, 0.0]);
    let left = |name: &'static str| (name, [9000.0, 0.0, 0.0]);
    let steps = |s: &mut Session, what: &str, at_100: &[(&str, [f64; 3])], at_150: &[(&str, [f64; 3])]| {
        for l in [100.0, 150.0, 100.0, 150.0] {
            set(s, "L", l);
            let want = if l < 120.0 { at_100 } else { at_150 };
            has(s, &format!("{what}, L = {l}"), want);
            has(&from_text(s), &format!("{what}, L = {l}, reopened"), want);
        }
    };
    let of_the_left = [left("Bar"), middle("Bar (1)", 100.0)];
    let of_the_left_long = [left("Bar"), end("Bar (1)"), middle("Bar (2)", 150.0)];
    let of_the_middle = [middle("Bar", 100.0), left("Bar (1)")];
    let of_the_middle_long = [middle("Bar", 150.0), end("Bar (1)"), left("Bar (2)")];
    for made in [100.0, 150.0] {
        let mut s = bar_cut_twice(made, json!([10, 15, 5]));
        steps(&mut s, &format!("left piece, made at {made}"), &of_the_left, &of_the_left_long);
        let mut s = bar_cut_twice(made, json!([60, 15, 5]));
        steps(&mut s, &format!("middle piece, made at {made}"), &of_the_middle, &of_the_middle_long);
    }
}

/// Both prongs are on the same side of the plane: the picked one is told by a face only it has.
#[test]
fn a_prong_picked_for_the_name_stays_picked() {
    let mut s = fork_split(json!({"keep_name_at": [32, 5, 5]}));
    for w in [40.0, 80.0, 40.0, 80.0] {
        set(&mut s, "W", w);
        for (when, s) in [("live", &s), ("reopened", &from_text(&s))] {
            let all = bodies(s);
            assert_eq!(all.len(), 3, "W = {w}, {when}: {all:?}");
            let [(_, want)] = right_prong(w);
            assert!(all[0].0 == "Fork" && all[0].1.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6), "W = {w}, {when}: {all:?}");
        }
    }
}

/// An edit sends the saved point again, as the window does. With W = 20 that point, at x = 32, is in no piece any more,
/// and with W = 80 it is in the left prong. The right one stays the picked one, also where the edit moves the plane.
#[test]
fn an_edit_that_sends_the_saved_point_again_keeps_the_picked_prong() {
    for (pick, count) in [(json!({"trim_piece": {"sides": [false], "at": [32, 5, 5]}}), 1), (json!({"keep_name_at": [32, 5, 5]}), 3)] {
        let mut s = fork_split(pick.clone());
        for (w, y) in [(20.0, 10.0), (20.0, 8.0), (80.0, 8.0), (80.0, 10.0)] {
            set(&mut s, "W", w);
            let mut params = json!({"body": "Fork", "trim_planes": [{"origin": [0, y, 0], "normal": [0, 1, 0]}]});
            params.as_object_mut().unwrap().append(&mut pick.as_object().unwrap().clone());
            run(&mut s, "timeline.redefine", json!({"feature": "Split", "command": "solid.split_body", "params": params}));
            let all = bodies(&s);
            let want = [10.0 * y * (w / 2.0 - 2.0), w / 2.0 + 2.0, 0.0];
            assert_eq!(all.len(), count, "{pick}, W = {w}, y = {y}: {all:?}");
            assert!(all[0].0 == "Fork" && all[0].1.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6), "{pick}, W = {w}, y = {y}: {all:?}");
        }
    }
}

/// The one piece a trim keeps stays the picked one when the plane moves. With the plane turned over its side is the
/// other half of the fork, and the point, which decides again, lies outside that: the edit is refused and
/// nothing changes. The rest of the fork has the picked prong's outer face too.
#[test]
fn a_trim_plane_turned_over_does_not_keep_what_is_across_it() {
    let across = |y: &str, x_dir: [i32; 3], y_dir: [i32; 3]| {
        let plane = json!({"type": "placed", "origin": ["0", y, "0"], "x_dir": x_dir, "y_dir": y_dir});
        json!({"feature": "Split", "set": {"plane_trim": {"planes": [plane]}}})
    };
    let mut s = fork();
    let refused = s.execute("timeline.edit", &across("10", [1, 0, 0], [0, 0, 1]));
    assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("can no longer be identified")), "{refused:?}");
    has(&s, "refused", &right_prong(40.0));
    set(&mut s, "W", 80.0);
    has(&s, "W = 80", &right_prong(80.0));
    run(&mut s, "timeline.edit", across("12", [0, 0, 1], [1, 0, 0]));
    has(&s, "plane moved", &[("Fork", [120.0 * 38.0, 42.0, 0.0])]);
}

/// A run of edits that is evaluated at its end picks as the same edits one by one do: a split put on a plane that
/// the run turned over goes by its point, and a pick the run edits is not taken for the one from before it.
#[test]
fn a_run_of_edits_picks_as_the_edits_one_by_one() {
    let edit = |s: &mut Session, feature: &str, set: Value| {
        run(s, "timeline.edit", json!({"feature": feature, "set": set}));
    };
    let mut records = Vec::new();
    for deferred in [false, true] {
        let mut s = bar_by_a_turning_plane(plane(json!(30), 1), [60, 15, 5]);
        s.set_defer_edit_refreshes(deferred);
        edit(&mut s, "Turning", json!({"plane": {"angle": "180 deg"}}));
        s.set_defer_edit_refreshes(false);
        edit(&mut s, "Split", json!({"plane": {"type": "construction", "name": "Turning"}}));
        has(&s, &format!("on the turned plane, deferred {deferred}"), &right_lifted(30.0));
        records.push(record(&s));

        let mut s = bar(json!([60, 15, 5]));
        s.set_defer_edit_refreshes(deferred);
        edit(&mut s, "Split", json!({"keep_name_at": [10, 15, 5]}));
        s.set_defer_edit_refreshes(false);
        edit(&mut s, "Box", json!({"height": "10 mm"}));
        has(&s, &format!("picked again, deferred {deferred}"), &left_lifted(30.0));
        edit(&mut s, "Split", json!({"plane.origin": [70, 0, 0]}));
        has(&s, &format!("picked again and moved, deferred {deferred}"), &left_lifted(70.0));
    }
    assert_eq!(records[0], records[1]);
}

/// The bar with a construction plane `Turning` at x = 30 that parameter A turns about the edge there, split by
/// `by`, with `Bar` picked at `at` and lifted.
fn bar_by_a_turning_plane(by: Value, at: [i32; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "0 deg"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 30, "height": 10, "body_name": "Bar", "name": "Box"}));
    run(&mut s, "construct.plane.offset", json!({"name": "Middle", "base": "YZ", "offset": 30}));
    let turning = json!({"name": "Turning", "base": "Middle", "axis": {"origin": [30, 0, 0], "dir": [0, 0, 1]}, "angle": "A"});
    run(&mut s, "construct.plane.at_angle", turning);
    run(&mut s, "solid.split_body", json!({"body": "Bar", "plane": by, "keep_name_at": at, "name": "Split"}));
    run(&mut s, "solid.move", json!({"bodies": ["Bar"], "translate": [0, 0, 50], "name": "Lift"}));
    s
}

/// What the split records of its piece.
pub(super) fn record(s: &Session) -> Option<Vec<(u64, String)>> {
    s.doc.features.iter().find(|f| f.name == "Split").unwrap().name_kept_by.clone()
}

pub(super) fn turn(s: &mut Session, degrees: i32) {
    run(s, "parameters.change", json!({"name": "A", "expression": format!("{degrees} deg")}));
}

/// The plane is turned over by its parameter or by an edit of the construction plane, not of the split. Its sides
/// are the other way round then, so the point decides, as in 0.78.0, and the record holds again once the
/// plane is turned back.
#[test]
fn a_plane_turned_over_upstream_leaves_the_name_on_the_piece_at_the_point() {
    let mut s = bar_by_a_turning_plane(json!("Turning"), [60, 15, 5]);
    has(&s, "made", &right_lifted(30.0));
    let picked = record(&s);
    assert_eq!(serde_json::to_value(&picked).unwrap(), json!([[1, "picked"], [1, "piece:0"], [1, "looks:100,0,0"]]));
    let check = |s: &Session, when: &str| {
        has(s, when, &right_lifted(30.0));
        has(&from_text(s), &format!("{when}, reopened"), &right_lifted(30.0));
        assert_eq!(record(s), picked, "{when}");
    };
    for angle in [180, 0, 180, 0] {
        turn(&mut s, angle);
        check(&s, &format!("A = {angle}"));
    }
    for angle in ["180 deg", "0 deg"] {
        run(&mut s, "timeline.edit", json!({"feature": "Turning", "set": {"plane": {"angle": angle}}}));
        check(&s, &format!("Turning at {angle}"));
    }
    run(&mut s, "edit.undo", json!({}));
    check(&s, "undone, at 180 deg");
}

/// A plane that tilts by 30 deg looks the same way: the picked piece keeps the name, also where the point is in the
/// other one. The piece loses or gains a wedge of 30 x 30 tan 30 / 2 x 10 mm.
#[test]
fn a_tilted_plane_keeps_the_picked_piece() {
    let wedge = 4500.0 * (1.0f64 / 3.0).sqrt();
    let mut s = bar_by_a_turning_plane(json!("Turning"), [36, 28, 5]);
    for (angle, volume, left) in [(30, 21000.0 + wedge, 30.0 - 30.0 * (1.0f64 / 3.0).sqrt()), (-30, 21000.0 - wedge, 30.0), (0, 21000.0, 30.0)] {
        turn(&mut s, angle);
        has(&s, &format!("A = {angle}"), &[("Bar", [volume, left, 50.0]), ("Bar (1)", [30000.0 - volume, 0.0, 0.0])]);
    }
}

/// The one piece kept, by a plane turned over upstream: its side is the other half of the fork then, where the point
/// is not, so the split fails, as in 0.78.0. Turned back, it is the picked prong again.
#[test]
fn a_trim_plane_turned_over_upstream_does_not_keep_what_is_across_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "0 deg"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
    let gap = json!({"corner": [18, -5, -5], "length": 4, "width": 25, "height": 40, "operation": "cut", "targets": ["Fork"], "name": "Gap"});
    run(&mut s, "solid.box", gap);
    run(&mut s, "construct.plane.offset", json!({"name": "Middle", "base": "XZ", "offset": 10}));
    let turning = json!({"name": "Turning", "base": "Middle", "axis": {"origin": [0, 10, 0], "dir": [0, 0, 1]}, "angle": "A"});
    run(&mut s, "construct.plane.at_angle", turning);
    let kept = json!({"sides": [false], "at": [32, 5, 5]});
    run(&mut s, "solid.split_body", json!({"body": "Fork", "trim_planes": ["Turning"], "trim_piece": kept, "name": "Split"}));
    has(&s, "made", &right_prong(40.0));
    for _ in 0..2 {
        turn(&mut s, 180);
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.len() == 1 && failed[0].contains("can no longer be identified"), "{failed:?}");
        turn(&mut s, 0);
        has(&s, "turned back", &right_prong(40.0));
    }
}

/// A side in one piece when it was picked, and in two once the gap is deeper than the plane: the record doesn't tell
/// which of the two, so the point does.
#[test]
fn a_picked_side_that_falls_apart_goes_by_the_point() {
    for (at, prong) in [([32, 5, 5], 22.0), ([5, 5, 5], 0.0)] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "D", "expression": "8 mm"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
        let gap = json!({"corner": [18, -5, -5], "length": 4, "width": "D+5", "height": 40, "operation": "cut", "targets": ["Fork"], "name": "Gap"});
        run(&mut s, "solid.box", gap);
        let across = json!({"origin": [0, 10, 0], "normal": [0, 1, 0]});
        run(&mut s, "solid.split_body", json!({"body": "Fork", "plane": across, "keep_name_at": at, "name": "Split"}));
        for (d, volume, x) in [(5.0, 3800.0, 0.0), (20.0, 1800.0, prong), (5.0, 3800.0, 0.0)] {
            set(&mut s, "D", d);
            let named = bodies(&s).remove(0);
            assert!(named.0 == "Fork" && (named.1[0] - volume).abs() < 1e-6 && (named.1[1] - x).abs() < 1e-6, "{at:?}, D = {d}: {named:?}");
        }
    }
}

/// The front of the fork is in one piece while the plane is at y = 25 and in two prongs at y = 10, which come before
/// the back in the list. The back stays the picked piece, and of the prongs the one at the point is it. A point
/// at y = 22 is across the plane then: a prong still has the name, and not the back, where the point is.
#[test]
fn a_side_that_falls_into_two_does_not_give_the_name_across_the_plane() {
    let across = json!({"origin": [0, "Y", 0], "normal": [0, -1, 0]});
    for (tool, by) in [("trim_planes", json!([across])), ("plane", across.clone())] {
        for (at, whole, apart, left) in
            [([32, 28, 5], 2000.0, 7600.0, Some(0.0)), ([32, 5, 5], 9200.0, 1800.0, Some(22.0)), ([32, 22, 5], 9200.0, 1800.0, None)]
        {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "Y", "expression": "25 mm"}));
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
            let gap = json!({"corner": [18, -5, -5], "length": 4, "width": 25, "height": 40, "operation": "cut", "targets": ["Fork"], "name": "Gap"});
            run(&mut s, "solid.box", gap);
            run(&mut s, "solid.split_body", json!({"body": "Fork", tool: by, "keep_name_at": at, "name": "Split"}));
            for (y, volume, x) in [(25.0, whole, Some(0.0)), (10.0, apart, left), (25.0, whole, Some(0.0)), (10.0, apart, left)] {
                set(&mut s, "Y", y);
                for (when, s) in [("live", &s), ("reopened", &from_text(&s))] {
                    let named = bodies(s).remove(0);
                    let there = x.is_none_or(|x: f64| (named.1[1] - x).abs() < 1e-6);
                    assert!(named.0 == "Fork" && (named.1[0] - volume).abs() < 1e-6 && there, "{tool}, {at:?}, y = {y}, {when}: {named:?}");
                }
            }
        }
    }
}

/// The picked prong is cut off the fork. The other prong, on the same side, has none of its faces and doesn't get the
/// name: the split fails, as in 0.78.0, until the picked one is back.
#[test]
fn a_picked_prong_that_is_gone_does_not_leave_its_name_to_the_other() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "60 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
    for (name, x, length, width) in [("Gap", json!(18), 4, 25), ("Off", json!("R"), 30, 19)] {
        let gap =
            json!({"corner": [x, -5, -5], "length": length, "width": width, "height": 40, "operation": "cut", "targets": ["Fork"], "name": name});
        run(&mut s, "solid.box", gap);
    }
    let across = json!([{"origin": [0, 10, 0], "normal": [0, 1, 0]}]);
    run(&mut s, "solid.split_body", json!({"body": "Fork", "trim_planes": across, "keep_name_at": [32, 5, 5], "name": "Split"}));
    for _ in 0..2 {
        for (r, volume) in [(60.0, 1800.0), (38.0, 1600.0)] {
            set(&mut s, "R", r);
            let all = bodies(&s);
            assert!(
                all.len() == 3 && all[0].0 == "Fork" && (all[0].1[0] - volume).abs() < 1e-6 && (all[0].1[1] - 22.0).abs() < 1e-6,
                "R = {r}: {all:?}"
            );
        }
        set(&mut s, "R", 20.0);
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.len() == 1 && failed[0].contains("outside every split piece"), "{failed:?}");
    }
}

/// The one piece a trim keeps, picked at y = 22: with the plane at y = 10 the point is in neither prong. No prong is taken
/// in its place, since the other would be cut away: the split fails, as in 0.78.0, until the plane is back.
#[test]
fn a_kept_side_that_falls_into_two_fails_without_the_point() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Y", "expression": "25 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
    let gap = json!({"corner": [18, -5, -5], "length": 4, "width": 25, "height": 40, "operation": "cut", "targets": ["Fork"], "name": "Gap"});
    run(&mut s, "solid.box", gap);
    let across = json!([{"origin": [0, "Y", 0], "normal": [0, -1, 0]}]);
    let kept = json!({"sides": [true], "at": [32, 22, 5]});
    run(&mut s, "solid.split_body", json!({"body": "Fork", "trim_planes": across, "trim_piece": kept, "name": "Split"}));
    for _ in 0..2 {
        has(&s, "at y = 25", &[("Fork", [9200.0, 0.0, 0.0])]);
        set(&mut s, "Y", 10.0);
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.len() == 1 && failed[0].contains("can no longer be identified"), "{failed:?}");
        set(&mut s, "Y", 25.0);
    }
}

/// Before the first edit of a design from 0.78.0 its split alone is evaluated. What is before the split has its results
/// from the session.
#[test]
fn an_older_design_is_evaluated_from_its_split_on() {
    for (file, split) in [("split-name-picked-0.78.0.sc", 1), ("split-piece-kept-0.78.0.sc", 2)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        let model = crate::cmd::split_picks::evaluated_between(&s, split, split);
        // None where opening had evaluated the split already.
        assert!(model.last_recomputed <= 1, "{file}: {}", model.last_recomputed);
        let result = &model.results[split];
        let record = result.state.name_kept_by(result.id).unwrap();
        assert!(result.name == "Split" && record.iter().any(|(_, entry)| entry == "picked"), "{file}: {record:?}");
    }
}

/// A second gap takes the end off the picked prong. The faces that told the prong are on two pieces then, and the
/// point decides: the name doesn't go with the end face.
#[test]
fn a_picked_prong_cut_in_two_goes_by_the_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
    for (name, x) in [("Gap", 18), ("Second gap", 58)] {
        let gap = json!({"corner": [x, -5, -5], "length": 4, "width": 25, "height": 40, "operation": "cut", "targets": ["Fork"], "name": name});
        run(&mut s, "solid.box", gap);
    }
    let second = |s: &mut Session, off: bool| {
        run(s, "timeline.suppress", json!({"feature": "Second gap", "suppressed": off}));
    };
    second(&mut s, true);
    let across = json!([{"origin": [0, 10, 0], "normal": [0, 1, 0]}]);
    let kept = json!({"sides": [false], "at": [40, 5, 5]});
    run(&mut s, "solid.split_body", json!({"body": "Fork", "trim_planes": across, "trim_piece": kept, "name": "Split"}));
    has(&s, "made", &[("Fork", [7800.0, 22.0, 0.0])]);
    for (off, volume) in [(false, 3600.0), (true, 7800.0), (false, 3600.0)] {
        second(&mut s, off);
        has(&s, &format!("second gap off: {off}"), &[("Fork", [volume, 22.0, 0.0])]);
    }
}

/// The fork is turned over before it is split: the prong that was picked, 26 mm wide, is on the other side then, and
/// it stays the picked one. (0.78.0 keeps the narrow prong, which is at the point then.)
#[test]
fn a_picked_prong_stays_picked_when_the_body_is_turned() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "0 deg"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Fork", "name": "Box"}));
    let gap = json!({"corner": [10, -5, -5], "length": 4, "width": 25, "height": 40, "operation": "cut", "targets": ["Fork"], "name": "Gap"});
    run(&mut s, "solid.box", gap);
    run(&mut s, "solid.move", json!({"bodies": ["Fork"], "axis": [0, 1, 0], "origin": [20, 0, 5], "angle": "A", "name": "Turn"}));
    let across = json!([{"origin": [0, 10, 0], "normal": [0, 1, 0]}]);
    let kept = json!({"sides": [false], "at": [32, 5, 5]});
    run(&mut s, "solid.split_body", json!({"body": "Fork", "trim_planes": across, "trim_piece": kept, "name": "Split"}));
    for (angle, left) in [(0, 14.0), (180, 0.0), (0, 14.0)] {
        turn(&mut s, angle);
        has(&s, &format!("A = {angle}"), &[("Fork", [2600.0, left, 0.0])]);
    }
}

/// Two arcs of a tube have all their faces from the same faces of it, so nothing tells the picked one and the point
/// goes on deciding. That is looked for once, also where the edit runs on a copy the session takes over, as in the
/// window. A copy with another design brings nothing of this one: its ids are other features.
#[test]
fn a_pick_nothing_tells_is_looked_for_once() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 12, "height": "H", "body_name": "Tube", "name": "Rod"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": "H", "operation": "cut", "targets": ["Tube"], "name": "Bore"}));
    let across = json!([{"origin": [0, -5, 0], "normal": [0, 1, 0]}, {"origin": [0, 5, 0], "normal": [0, 1, 0]}]);
    let kept = json!({"sides": [true, false], "at": [11, 0, 5]});
    run(&mut s, "solid.split_body", json!({"body": "Tube", "trim_planes": across, "trim_piece": kept, "name": "Split"}));
    let split = s.doc.features.iter().find(|f| f.name == "Split").unwrap().id;
    let mut copy = s.scratch();
    set(&mut copy, "H", 12.0);
    assert!(copy.split_picks_asked.contains(&split));
    s.accept_computed(copy).unwrap();
    assert!(s.split_picks_asked.contains(&split));
    let all = bodies(&s);
    assert!(all.len() == 1 && all[0].1[1] > 8.0, "{all:?}");
    let mut copy = s.scratch();
    run(&mut copy, "file.new", json!({}));
    s.accept_computed(copy).unwrap();
    assert!(s.split_picks_asked.is_empty());
}
