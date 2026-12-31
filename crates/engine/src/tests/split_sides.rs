//! #45528: a bar cut by several planes at once, no piece picked. The piece that has the name keeps it when the bar
//! grows past the next plane or ends before it, and its place among the pieces is another one.
//!
//! The bar is L x 30 x 10 mm, cut at x = 30 and x = 120: 300 mm³ for each mm of a piece's length.

use super::split_picks::{bar_cut_twice, bodies, from_text, has, plane, record, set, turn};
use super::*;

/// The bar with `Bar`, the largest piece, lifted by 50 mm.
fn lifted(mut s: Session) -> Session {
    run(&mut s, "solid.move", json!({"bodies": ["Bar"], "translate": [0, 0, 50], "name": "Lift"}));
    s
}

/// `Bar` between the planes, lifted, and the others as they are.
fn middle_lifted(l: f64) -> Vec<(&'static str, [f64; 3])> {
    if l > 120.0 {
        vec![("Bar", [27000.0, 30.0, 50.0]), ("Bar (1)", [300.0 * (l - 120.0), 120.0, 0.0]), ("Bar (2)", [9000.0, 0.0, 0.0])]
    } else {
        vec![("Bar", [300.0 * (l - 30.0), 30.0, 50.0]), ("Bar (1)", [9000.0, 0.0, 0.0])]
    }
}

/// `Bar` alone: volume and least x.
#[track_caller]
fn bar_is(s: &Session, when: &str, volume: f64, x: f64) {
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{when}: {failed:?}");
    let all = bodies(s);
    let is = |named: &(String, [f64; 3])| named.0 == "Bar" && (named.1[0] - volume).abs() < 1e-6 && (named.1[1] - x).abs() < 1e-6;
    assert!(all.iter().any(is), "{when}: {all:?}, not {volume} from x = {x}");
}

/// The bar of length `l` with its planes at `cuts`.
fn bar_cut_at(l: f64, cuts: &[Value]) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": format!("{l} mm")}));
    run(&mut s, "parameters.add", json!({"name": "K", "expression": "120 mm"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "L", "width": 30, "height": 10, "body_name": "Bar", "name": "Box"}));
    let planes: Vec<Value> = cuts.iter().map(|x| plane(x.clone(), 1)).collect();
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": Value::Array(planes), "name": "Split"}));
    s
}

/// The issue's two tables, up and down again, each step also read back from the design's text alone, and changed
/// from there.
#[test]
fn the_piece_between_the_planes_keeps_the_name() {
    for made in [100.0, 150.0] {
        let mut s = lifted(bar_cut_twice(made, Value::Null));
        has(&s, &format!("made at {made}"), &middle_lifted(made));
        for l in [125.0, 150.0, 100.0, 150.0, 100.0] {
            set(&mut s, "L", l);
            has(&s, &format!("made at {made}, L = {l}"), &middle_lifted(l));
            let mut fresh = from_text(&s);
            has(&fresh, &format!("made at {made}, L = {l}, reopened"), &middle_lifted(l));
            for then in [140.0, 90.0] {
                set(&mut fresh, "L", then);
                has(&fresh, &format!("made at {made}, L = {l}, reopened, then {then}"), &middle_lifted(then));
            }
        }
    }
}

/// Saved by 0.78.0 with the place of the piece alone. The design opens as it was saved, and the side of the piece
/// is stored before its first edit, which is no unsaved change.
#[test]
fn a_split_saved_by_0_78_keeps_the_name_on_its_piece() {
    for (file, made, other) in
        [("split-between-planes-two-pieces-0.78.0.sc", 100.0, 150.0), ("split-between-planes-three-pieces-0.78.0.sc", 150.0, 100.0)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        has(&s, &format!("{file}, opened"), &middle_lifted(made));
        crate::cmd::split_picks::settle(&mut s);
        assert!(!s.document_differs(), "{file}");
        set(&mut s, "L", other);
        has(&s, &format!("{file}, L = {other}"), &middle_lifted(other));
        run(&mut s, "edit.undo", json!({}));
        has(&s, &format!("{file}, undone"), &middle_lifted(made));
        run(&mut s, "edit.redo", json!({}));
        has(&s, &format!("{file}, redone"), &middle_lifted(other));
    }
}

/// Of three pieces the end of the bar was told by its end face, which goes over to the new end piece. So does the
/// name of a design that has that face alone, until its side is stored.
#[test]
fn an_end_piece_keeps_the_name_when_its_end_face_goes_to_a_new_one() {
    let mut s = bar_cut_at(180.0, &[json!(30), json!(60), json!(250)]);
    bar_is(&s, "made", 36000.0, 60.0);
    let entries = record(&s).unwrap();
    assert_eq!(entries[0], (1, "F1:+x".to_string()));
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let split = file["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Split").unwrap();
    split["name_kept_by"] = json!([[1, "F1:+x"]]);
    let mut old = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    old.refresh();
    for (what, s) in [("made", &mut s), ("saved before", &mut old)] {
        for (l, volume) in [(300.0, 57000.0), (180.0, 36000.0), (300.0, 57000.0)] {
            set(s, "L", l);
            bar_is(s, &format!("{what}, L = {l}"), volume, 60.0);
        }
    }
}

/// Where no piece is on the recorded sides, the place decides as in 0.78.0, and the piece has the name again once
/// it is back.
#[test]
fn a_piece_that_is_gone_has_the_name_again_when_it_is_back() {
    let mut s = bar_cut_at(150.0, &[json!(30), json!("K")]);
    for (k, volume, x) in [(120.0, 27000.0, 30.0), (25.0, 1500.0, 25.0), (30.0, 9000.0, 0.0), (90.0, 18000.0, 30.0), (120.0, 27000.0, 30.0)] {
        set(&mut s, "K", k);
        bar_is(&s, &format!("K = {k}"), volume, x);
    }
    // At 25 mm no plane reaches the bar, and the split fails.
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "25 mm"}));
    assert!(s.model.results.iter().any(|r| r.error.is_some()));
    for (l, volume) in [(100.0, 21000.0), (150.0, 27000.0)] {
        set(&mut s, "L", l);
        bar_is(&s, &format!("L = {l}"), volume, 30.0);
    }
}

/// A plane that looks the other way changes the sides. The first entry decides then, as in 0.78.0: with the second
/// plane turned over, and where the body turns together with a plane on its face. Turned back, the side holds.
#[test]
fn a_plane_turned_over_leaves_the_sides_for_when_it_is_back() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "100 mm"}));
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "0 deg"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": "L", "width": 30, "height": 10, "body_name": "Bar", "name": "Box"}));
    run(&mut s, "construct.plane.offset", json!({"name": "Middle", "base": "YZ", "offset": 120}));
    let turning = json!({"name": "Turning", "base": "Middle", "axis": {"origin": [120, 0, 0], "dir": [0, 0, 1]}, "angle": "A"});
    run(&mut s, "construct.plane.at_angle", turning);
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": [plane(json!(30), 1), "Turning"], "name": "Split"}));
    let sides = record(&s);
    for (angle, l, volume) in [(180, 100.0, 21000.0), (180, 150.0, 27000.0), (0, 150.0, 27000.0), (0, 100.0, 21000.0)] {
        turn(&mut s, angle);
        set(&mut s, "L", l);
        bar_is(&s, &format!("A = {angle}, L = {l}"), volume, 30.0);
        assert_eq!(record(&s), sides, "A = {angle}, L = {l}");
    }

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "0 deg"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 30, "height": 10, "body_name": "Bar", "name": "Box"}));
    run(&mut s, "solid.move", json!({"bodies": ["Bar"], "axis": [0, 0, 1], "origin": [50, 15, 5], "angle": "A", "name": "Turn"}));
    run(&mut s, "construct.plane.offset", json!({"name": "Near", "base": {"face": [0, 15, 5]}, "offset": -30}));
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": ["Near"], "name": "Split"}));
    for (angle, x) in [(0, 30.0), (180, 0.0), (0, 30.0)] {
        turn(&mut s, angle);
        bar_is(&s, &format!("turned together, A = {angle}"), 21000.0, x);
    }
}

/// One plane in a plane trim: the side in front of it falls apart, and its second piece takes the place that the
/// piece behind had.
#[test]
fn a_side_that_falls_apart_does_not_move_the_name() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "8 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Bar", "name": "Box"}));
    let gap = json!({"corner": [18, -5, -5], "length": 4, "width": "D+5", "height": 40, "operation": "cut", "targets": ["Bar"], "name": "Gap"});
    run(&mut s, "solid.box", gap);
    let across = json!([{"origin": [0, 12, 0], "normal": [0, -1, 0]}]);
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": across, "name": "Split"}));
    for (d, volume) in [(8.0, 7200.0), (20.0, 6880.0), (8.0, 7200.0), (20.0, 6880.0)] {
        set(&mut s, "D", d);
        bar_is(&s, &format!("D = {d}"), volume, 0.0);
    }
}

/// Both sides fall apart, the front first: the name stays behind the plane, on one of the two pieces there, and is on
/// the whole of it again. (In 0.78.0 it goes to a piece of the front.)
#[test]
fn a_named_side_that_falls_apart_keeps_the_name_on_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "D", "expression": "8 mm"}));
    run(&mut s, "parameters.add", json!({"name": "E", "expression": "28 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Bar", "name": "Box"}));
    for (name, corner, width) in [("Gap", json!([18, -5, -5]), json!("D+5")), ("Back gap", json!([10, "E", -5]), json!(30))] {
        let gap = json!({"corner": corner, "length": 4, "width": width, "height": 40, "operation": "cut", "targets": ["Bar"], "name": name});
        run(&mut s, "solid.box", gap);
    }
    let across = json!([{"origin": [0, 12, 0], "normal": [0, -1, 0]}]);
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": across, "name": "Split"}));
    for (name, mm, behind) in [("D", 13.0, vec![7080.0]), ("E", 11.0, vec![4640.0, 1800.0]), ("E", 28.0, vec![7080.0]), ("D", 8.0, vec![7120.0])] {
        set(&mut s, name, mm);
        let named = bodies(&s).remove(0);
        assert!(named.0 == "Bar" && behind.iter().any(|volume: &f64| (named.1[0] - volume).abs() < 1e-6), "{name} = {mm}: {named:?}");
    }
}

/// Edits of the split: planes that move keep the piece, and a pick that is given and taken away leaves it.
#[test]
fn an_edit_of_the_split_keeps_the_piece_between_the_planes() {
    let mut s = bar_cut_twice(150.0, Value::Null);
    let moved = json!({"body": "Bar", "trim_planes": [plane(json!(40), 1), plane(json!(110), 1)]});
    run(&mut s, "timeline.redefine", json!({"feature": "Split", "command": "solid.split_body", "params": moved}));
    for (l, volume) in [(150.0, 21000.0), (100.0, 18000.0), (150.0, 21000.0)] {
        set(&mut s, "L", l);
        bar_is(&s, &format!("planes moved, L = {l}"), volume, 40.0);
    }
    // With a plane more the place decides which piece that is, as in 0.78.0, and it is that piece from then on.
    let more = json!({"body": "Bar", "trim_planes": [plane(json!(40), 1), plane(json!(70), 1), plane(json!(110), 1)]});
    run(&mut s, "timeline.redefine", json!({"feature": "Split", "command": "solid.split_body", "params": more}));
    for (l, volume) in [(150.0, 12000.0), (100.0, 9000.0), (150.0, 12000.0)] {
        set(&mut s, "L", l);
        bar_is(&s, &format!("a plane added, L = {l}"), volume, 70.0);
    }

    let mut s = bar_cut_twice(150.0, Value::Null);
    let sides = record(&s);
    let pick = |s: &mut Session, at: Value| {
        run(s, "timeline.edit", json!({"feature": "Split", "set": {"keep_name_at": at}}));
    };
    pick(&mut s, json!([10, 15, 5]));
    for l in [100.0, 150.0] {
        set(&mut s, "L", l);
        bar_is(&s, &format!("left piece picked, L = {l}"), 9000.0, 0.0);
    }
    pick(&mut s, Value::Null);
    assert_eq!(record(&s), sides);
    for (l, volume) in [(150.0, 27000.0), (100.0, 21000.0)] {
        set(&mut s, "L", l);
        bar_is(&s, &format!("pick taken away, L = {l}"), volume, 30.0);
    }
}

/// The last release knows nothing of a pick's record and leaves it when it takes the point away. What the split had
/// recorded before the pick holds then.
#[test]
fn a_pick_an_older_build_took_away_is_not_read() {
    let mut s = bar_cut_twice(150.0, Value::Null);
    run(&mut s, "timeline.edit", json!({"feature": "Split", "set": {"keep_name_at": [10, 15, 5]}}));
    bar_is(&s, "picked", 9000.0, 0.0);
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let split = file["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Split").unwrap();
    assert!(split.as_object_mut().unwrap().remove("keep_name_at").is_some(), "{split}");
    let entries = split["name_kept_by"].as_array_mut().unwrap();
    let mark = entries.iter().position(|entry| *entry == json!([1, "picked"])).unwrap();
    assert!(mark > 1, "{entries:?}");
    // As it is, and with the place alone before the pick, as where 0.78.0 made the split.
    let mut placed = file.clone();
    let split = placed["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Split").unwrap();
    split["name_kept_by"].as_array_mut().unwrap().drain(1..mark);
    for (what, file) in [("with sides", file), ("with the place", placed)] {
        let mut old = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
        old.refresh();
        bar_is(&old, what, 27000.0, 30.0);
        for (l, volume) in [(100.0, 21000.0), (150.0, 27000.0)] {
            set(&mut old, "L", l);
            bar_is(&old, &format!("{what}, L = {l}"), volume, 30.0);
        }
    }
}

/// The largest pieces are two arcs of a tube between the planes. Nothing tells one from the other, so the record has
/// the place alone, as before, and that is looked at once and not before every edit.
#[test]
fn a_side_nothing_tells_is_looked_for_once() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 12, "height": "H", "body_name": "Bar", "name": "Rod"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": "H", "operation": "cut", "targets": ["Bar"], "name": "Bore"}));
    let across = json!([{"origin": [0, -9, 0], "normal": [0, 1, 0]}, {"origin": [0, 9, 0], "normal": [0, 1, 0]}]);
    run(&mut s, "solid.split_body", json!({"body": "Bar", "trim_planes": across, "name": "Split"}));
    let place = record(&s).unwrap();
    assert!(place.len() == 1 && place[0].1.starts_with("piece:"), "{place:?}");
    let split = s.doc.features.iter().find(|f| f.name == "Split").unwrap().id;
    let doc = s.doc.clone();
    crate::cmd::split_picks::settle(&mut s);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.split_picks_asked.contains(&split));
    set(&mut s, "H", 12.0);
    assert_eq!(record(&s).unwrap(), place);
}
