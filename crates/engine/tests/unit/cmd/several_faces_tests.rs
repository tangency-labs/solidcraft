//! Transform Face with `faces` (#29371): all walls of a slot or a hole, or a part's end with its chamfer
//! or rounds, moved as one piece. The parts and numbers are the ones of the issue.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::api::record::Vec3;

use crate::Session;

const CMD: &str = "solid.transform_face";

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

fn refused(s: &mut Session, params: Value) -> String {
    let features = s.doc.features.len();
    let error = s.execute(CMD, &params).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{params} is not refused"));
    assert_eq!(s.doc.features.len(), features, "{params}");
    error
}

fn no_errors(s: &Session) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// The volume of the design, and where its middle of mass is along X.
fn measured(s: &mut Session) -> (f64, f64) {
    no_errors(s);
    let all = run(s, "inspect.measure", json!({}));
    let volume = all["total"]["volume_mm3"].as_f64().unwrap();
    (volume, all["bodies"][0]["center_of_mass"][0].as_f64().unwrap())
}

/// Whether the one body has a face at `p`.
fn face_at(s: &Session, p: [f64; 3]) -> bool {
    let st = s.model.state();
    st.bodies[0].body.face_at_point(Vec3::new(p[0], p[1], p[2])).unwrap().is_some()
}

/// The 60 x 40 x 10 plate with a through slot whose round ends are about (20, 10) and (40, 10).
fn slotted() -> Session {
    let mut s = crate::session();
    for (command, params) in [
        ("solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"})),
        ("sketch.create", json!({"plane": "XY", "name": "Slot"})),
        ("sketch.line", json!({"points": [[20, 7], [40, 7]]})),
        ("sketch.line", json!({"points": [[20, 13], [40, 13]]})),
        ("sketch.arc.three_point", json!({"start": [20, 13], "end": [20, 7], "through": [17, 10]})),
        ("sketch.arc.three_point", json!({"start": [40, 7], "end": [40, 13], "through": [43, 10]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Slot", "distance": 10, "operation": "cut", "targets": ["Plate"]})),
        ("parameters.add", json!({"name": "shift", "expression": "15 mm"})),
    ] {
        run(&mut s, command, params);
    }
    s
}

fn slot() -> Value {
    json!([[30, 7, 5], [30, 13, 5], [17, 10, 5], [43, 10, 5]])
}

const SLOTTED: f64 = 24_000.0 - (120.0 + 9.0 * PI) * 10.0;

#[test]
fn a_slot_moves_whole_and_follows_its_parameter() {
    let mut s = slotted();
    run(&mut s, CMD, json!({"faces": slot(), "translate": [0, "shift", 0], "name": "Slide"}));
    let check = |s: &mut Session, y: f64| {
        let (volume, _) = measured(s);
        assert!((volume - SLOTTED).abs() < 1e-6, "{volume}");
        for p in [[30.0, 7.0 + y, 5.0], [30.0, 13.0 + y, 5.0], [17.0, 10.0 + y, 5.0], [43.0, 10.0 + y, 5.0]] {
            assert!(face_at(s, p), "{p:?}");
        }
    };
    check(&mut s, 15.0);
    run(&mut s, "parameters.change", json!({"name": "shift", "expression": "-2 mm"}));
    check(&mut s, -2.0);
    run(&mut s, "parameters.change", json!({"name": "shift", "expression": "20 mm"}));
    check(&mut s, 20.0);
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, -2.0);
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&mut again, -2.0);
    // edited, with the faces by name
    let names = s.doc.find_feature("Slide").unwrap().face_names.clone();
    assert!(names.len() == 4 && names.iter().all(|name| !name.is_empty()), "{names:?}");
    let params = json!({"faces": names, "body": "Plate", "translate": [3, 4, 0]});
    run(&mut s, "timeline.redefine", json!({"feature": "Slide", "command": CMD, "params": params}));
    let (volume, _) = measured(&mut s);
    assert!((volume - SLOTTED).abs() < 1e-6 && face_at(&s, [20.0, 14.0, 5.0]) && face_at(&s, [46.0, 14.0, 5.0]), "{volume}");
}

#[test]
fn a_pin_is_shortened_with_its_chamfer() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 1.5, "height": 20, "center": [0, 0, 0], "operation": "new", "body_name": "Pin"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[1.5, 0, 20]], "distance": 0.6, "body": "Pin"}));
    run(&mut s, CMD, json!({"faces": [[0, 0, 20], [1.2, 0, 19.7]], "translate": [0, 0, -4], "body": "Pin"}));
    let (volume, _) = measured(&mut s);
    assert!((volume - 111.6271).abs() < 1e-4, "{volume}");
    assert_eq!(s.model.state().bodies[0].body.face_count(), 4);
}

/// The plate of the issue, as it comes back from a STEP file: with the through wall alone moved the
/// volume is the same, so the middle of mass tells.
#[test]
fn a_counterbored_hole_moves_whole_on_an_imported_part() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 40, 20], [120, 40, 20]], "radius": 3, "body": "Plate"}));
    for (x, y) in [(25, 25), (95, 25), (25, 55), (95, 55)] {
        run(&mut s, "solid.cylinder", json!({"base": [x, y, 0], "diameter": 20, "height": 20, "operation": "cut", "targets": ["Plate"]}));
        run(&mut s, "solid.cylinder", json!({"base": [x, y, 16], "diameter": 24, "height": 4, "operation": "cut", "targets": ["Plate"]}));
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plate.step");
    run(&mut s, "file.export_step", json!({"path": path}));
    let mut t = crate::session();
    run(&mut t, "file.insert_step", json!({"path": path}));
    let (before, x) = measured(&mut t);
    assert!((before - 164_346.550898).abs() < 1e-4 && (x - 60.0).abs() < 1e-5, "{before} {x}");
    run(&mut t, CMD, json!({"faces": [[105, 25, 8], [107, 25, 18], [95, 36, 16]], "translate": [8, 0, 0]}));
    let (volume, x) = measured(&mut t);
    assert!((volume - before).abs() < 1e-4 && (x - 59.667235).abs() < 1e-5, "{volume} {x}");
}

#[test]
fn what_cannot_move_as_one_piece_is_refused_and_says_why() {
    let mut s = slotted();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new", "body_name": "Other"}));
    for (params, why) in [
        (json!({"faces": slot(), "translate": [0, 30, 0]}), "pass through another face"),
        (json!({"faces": slot(), "translate": [0, 1, 2]}), "would have to change its shape"),
        (json!({"faces": slot(), "translate": [0, 2, 0], "angle": "5 deg"}), "can't turn yet"),
        (json!({"faces": [[30, 7, 5], [100, 2, 2]], "translate": [0, 2, 0]}), "is not on a face of `Plate`"),
        (json!({"faces": [], "translate": [0, 2, 0]}), "faces"),
        (json!({"face": [30, 7, 5], "faces": slot(), "translate": [0, 2, 0]}), "give `face`, or `faces`"),
    ] {
        let error = refused(&mut s, params.clone());
        assert!(error.contains(why), "{params}: {error}");
    }
    // one face in the list is that face: it may turn, and its neighbours meet it again
    run(&mut s, CMD, json!({"faces": [[60, 20, 5]], "body": "Plate", "axis": [0, 1, 0], "angle": "5 deg"}));
    no_errors(&s);
}

/// A mirror of the step moves the same faces on the other side the other way, and a pattern moves
/// them the same way.
#[test]
fn a_mirror_and_a_pattern_repeat_the_move_of_all_faces() {
    for (repeat, params, x) in [
        ("solid.mirror", json!({"features": ["Shift"], "plane": "YZ"}), -25.0),
        ("solid.pattern.rectangular", json!({"features": ["Shift"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 40}), -15.0),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 10, "corner": [-40, -20, 0], "operation": "new", "body_name": "Plate"}));
        for x in [-20, 20] {
            run(&mut s, "solid.cylinder", json!({"base": [x, 0, 0], "diameter": 8, "height": 10, "operation": "cut", "targets": ["Plate"]}));
            run(&mut s, "solid.cylinder", json!({"base": [x, 0, 6], "diameter": 12, "height": 4, "operation": "cut", "targets": ["Plate"]}));
        }
        let (before, _) = measured(&mut s);
        run(&mut s, CMD, json!({"faces": [[24, 0, 3], [26, 0, 8], [20, 5, 6]], "translate": [5, 3, 0], "name": "Shift"}));
        run(&mut s, repeat, params);
        let (volume, _) = measured(&mut s);
        assert!((volume - before).abs() < 1e-6, "{repeat}: {volume}");
        for x in [25.0, x] {
            assert!(face_at(&s, [x + 4.0, 3.0, 3.0]) && face_at(&s, [x + 6.0, 3.0, 8.0]), "{repeat}: {x}");
        }
    }
}

/// A fillet made on the slot where it went follows it when the distance changes.
#[test]
fn a_later_fillet_follows_the_moved_slot() {
    let mut s = slotted();
    run(&mut s, CMD, json!({"faces": slot(), "translate": [0, "shift", 0]}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 22, 10]], "radius": 1, "body": "Plate"}));
    let (filleted, _) = measured(&mut s);
    assert!(filleted < SLOTTED - 1.0, "{filleted}");
    run(&mut s, "parameters.change", json!({"name": "shift", "expression": "4 mm"}));
    let (volume, _) = measured(&mut s);
    assert!((volume - filleted).abs() < 1e-6 && face_at(&s, [30.0, 17.0, 5.0]), "{volume} {filleted}");
}

/// A line that splits the plate's top ends on the slot: along it the slot moves, and the flat sides
/// beside it get longer and shorter, but it can't leave it.
#[test]
fn a_slot_moves_along_a_line_that_ends_on_it() {
    for by in [[0, 2, 0], [2, 0, 0]] {
        let mut s = slotted();
        run(&mut s, "solid.split_face", json!({"body": "Plate", "faces": [[5, 5, 10]], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
        let error = refused(&mut s, json!({"faces": slot(), "translate": [2, 2, 0]}));
        assert!(error.contains("would have to change its shape"), "{error}");
        run(&mut s, CMD, json!({"faces": slot(), "translate": by}));
        let (volume, _) = measured(&mut s);
        assert!((volume - SLOTTED).abs() < 1e-6, "{by:?}: {volume}");
    }
}
