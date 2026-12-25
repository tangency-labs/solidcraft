//! `config.scoped_edit`: a value or a suppression set in one, some or all configurations.

use crate::Session;
use serde_json::Value;
use solidcraft_derive::json;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command} {params}: {error}"))
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

fn row_id(s: &Session, name: &str) -> u64 {
    s.doc.configs.rows.iter().find(|r| r.name == name).unwrap().id
}

/// Three configurations, `Default` active, none with a column yet.
fn three_rows(s: &mut Session) {
    run(s, "config.configure", json!({}));
    for name in ["Two", "Three"] {
        run(s, "config.row", json!({"name": name}));
    }
    run(s, "config.activate", json!({"row": "Default"}));
}

/// The volume with each of `rows` active, then `Default` again.
fn volumes(s: &mut Session, rows: &[&str]) -> Vec<f64> {
    let found = rows
        .iter()
        .map(|row| {
            run(s, "config.activate", json!({"row": row}));
            volume(s).round()
        })
        .collect();
    run(s, "config.activate", json!({"row": "Default"}));
    found
}

/// A refused edit leaves the design, the table and the undo history as they were.
fn refused(s: &mut Session, params: Value) -> String {
    let (before, undo) = (s.doc.clone(), s.undo.len());
    let error = s.execute("config.scoped_edit", &params).unwrap_err().to_string();
    assert_eq!(s.doc.configs, before.configs, "{params}");
    assert_eq!(s.doc.param_values().0, before.param_values().0, "{params}");
    assert_eq!(s.undo.len(), undo, "{params}");
    error
}

const ROWS: [&str; 3] = ["Default", "Two", "Three"];

#[test]
fn a_value_goes_to_the_configurations_asked_for_and_undoes() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 10, "height": 10}));
    three_rows(&mut s);
    // No column: every configuration follows the design.
    run(&mut s, "config.scoped_edit", json!({"param": "W", "expression": "12 mm"}));
    assert!(s.doc.configs.columns.is_empty());
    assert_eq!(volumes(&mut s, &ROWS), [1200.0; 3]);

    run(&mut s, "config.scoped_edit", json!({"param": "W", "expression": "20 mm", "scope": {"mode": "this_configuration"}}));
    assert_eq!(volume(&mut s).round(), 2000.0);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.configs.columns.is_empty());
    assert_eq!(volume(&mut s).round(), 1200.0);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(volumes(&mut s, &ROWS), [2000.0, 1200.0, 1200.0]);

    let three = row_id(&s, "Three");
    run(&mut s, "config.scoped_edit", json!({"param": "W", "expression": "30 mm", "scope": {"mode": "specify", "rows": [three]}}));
    assert_eq!(volume(&mut s).round(), 2000.0, "the design is not in Three");
    assert_eq!(volumes(&mut s, &ROWS), [2000.0, 1200.0, 3000.0]);

    run(&mut s, "config.scoped_edit", json!({"param": "W", "expression": "40 mm", "scope": {"mode": "all_configurations"}}));
    assert_eq!(volumes(&mut s, &ROWS), [4000.0; 3]);
}

#[test]
fn a_suppression_goes_to_the_configurations_asked_for() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "origin": [50, 0, 0], "name": "Tall"}));
    three_rows(&mut s);
    let two = row_id(&s, "Two");
    run(&mut s, "config.scoped_edit", json!({"feature": "Tall", "suppressed": true, "scope": {"mode": "specify", "rows": [two]}}));
    assert_eq!(volumes(&mut s, &ROWS), [3000.0, 1000.0, 3000.0]);
    run(&mut s, "config.scoped_edit", json!({"feature": "Tall", "suppressed": true, "scope": {"mode": "this_configuration"}}));
    assert_eq!(volumes(&mut s, &ROWS), [1000.0, 1000.0, 3000.0]);
}

/// Without a column the configurations take the design's value, so an edit of the design that one
/// of them cannot take (`W = H` where that row has `H = W`) is refused.
#[test]
fn a_value_that_leaves_a_configuration_with_a_loop_is_refused() {
    let mut s = crate::session();
    for name in ["W", "H"] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": "10 mm"}));
    }
    three_rows(&mut s);
    let two = row_id(&s, "Two");
    run(&mut s, "config.scoped_edit", json!({"param": "H", "expression": "W", "scope": {"mode": "specify", "rows": [two]}}));
    let error = refused(&mut s, json!({"param": "W", "expression": "H"}));
    assert!(error.contains("Two"), "{error}");
}

/// A dimension measured to one side turns to the other side for a negative value when every
/// configuration gets it. The sketch is shared, so for only some of them it is refused.
#[test]
fn a_negative_dimension_is_turned_for_all_and_refused_for_some() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.point", json!({"point": [20, 5], "id": "hole", "construction": true, "connect": false}));
    run(&mut s, "sketch.circle.center", json!({"center": "hole", "diameter": 8}));
    let side = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "hole"], "type": "horizontal", "value": 20}))["param"].clone();
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "hole"], "type": "vertical", "value": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    three_rows(&mut s);
    let middle = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let b = &m["bodies"][0]["bbox"];
        (b["min"][0].as_f64().unwrap() + b["max"][0].as_f64().unwrap()) / 2.0
    };
    let two = row_id(&s, "Two");
    for scope in [json!({"mode": "this_configuration"}), json!({"mode": "specify", "rows": [two]})] {
        let error = refused(&mut s, json!({"param": side, "expression": "-12 mm", "scope": scope}));
        assert!(error.contains(side.as_str().unwrap()) && error.contains("positive"), "{error}");
        assert!((middle(&mut s) - 20.0).abs() < 1e-3);
    }
    // With a column, then for every configuration.
    run(&mut s, "config.scoped_edit", json!({"param": side, "expression": "15 mm", "scope": {"mode": "specify", "rows": [two]}}));
    run(&mut s, "config.scoped_edit", json!({"param": side, "expression": "-12 mm", "scope": {"mode": "all_configurations"}}));
    for row in ROWS {
        run(&mut s, "config.activate", json!({"row": row}));
        let x = middle(&mut s);
        assert!((x + 12.0).abs() < 1e-3, "{row}: {x}");
    }
}

/// One value for a folder cannot keep "only `A` is suppressed" in the configurations the edit
/// leaves alone, so it is refused naming both; for every configuration there is nothing to keep.
#[test]
fn a_folder_suppressed_in_part_is_refused_for_some_configurations() {
    let mut s = crate::session();
    let mut boxes = Vec::new();
    for (name, x) in [("A", 0), ("B", 50)] {
        boxes.push(run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "origin": [x, 0, 0], "name": name}))["feature"].clone());
    }
    let folder = run(&mut s, "timeline.group", json!({"name": "Pair", "features": boxes}))["group"].clone();
    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": true}));
    three_rows(&mut s);
    let this = json!({"mode": "this_configuration"});
    let error = refused(&mut s, json!({"folder": folder, "suppressed": true, "scope": this}));
    assert!(error.contains("`A`") && error.contains("`B`"), "{error}");
    assert_eq!(volumes(&mut s, &ROWS), [1000.0; 3]);

    run(&mut s, "timeline.suppress", json!({"feature": "A", "suppressed": false}));
    run(&mut s, "config.scoped_edit", json!({"folder": folder, "suppressed": true, "scope": this}));
    assert_eq!(s.doc.features.iter().filter(|f| f.suppressed).count(), 2);
    run(&mut s, "config.activate", json!({"row": "Two"}));
    assert_eq!(volume(&mut s).round(), 2000.0);
}

/// The table keeps naming a change no column holds after a scoped edit of something else, and does
/// not name the edited value itself.
#[test]
fn a_scoped_edit_keeps_earlier_changes_listed() {
    let build = |s: &mut Session| {
        run(s, "parameters.add", json!({"name": "W", "expression": "10 mm"}));
        run(s, "parameters.add", json!({"name": "H", "expression": "10 mm"}));
        run(s, "solid.box", json!({"length": "W", "width": 10, "height": "H", "name": "Block"}));
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 20, "origin": [50, 0, 0], "name": "Tall"}));
        three_rows(s);
    };
    let listed = |s: &mut Session| run(s, "config.update_from_design", json!({"row": "Default"}))["not_captured"].clone();
    for (scope, columns) in [("this_configuration", 1), ("all_configurations", 0)] {
        let mut s = crate::session();
        build(&mut s);
        run(&mut s, "timeline.suppress", json!({"feature": "Tall", "suppressed": true}));
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "12 mm"}));
        run(&mut s, "config.scoped_edit", json!({"param": "W", "expression": "20 mm", "scope": {"mode": scope}}));
        assert_eq!(s.doc.configs.columns.len(), columns);
        assert_eq!(listed(&mut s), json!(["suppress:Tall", "param:H"]), "{scope}");
    }
    // The other way round: a parameter changed first, then a scoped suppression.
    let mut s = crate::session();
    build(&mut s);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "12 mm"}));
    run(&mut s, "config.scoped_edit", json!({"feature": "Tall", "suppressed": true, "scope": {"mode": "all_configurations"}}));
    assert_eq!(listed(&mut s), json!(["param:H"]));
    // A text parameter is carried like a number.
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "label", "expression": "A", "unit": "text"}));
    build(&mut s);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "12 mm"}));
    run(&mut s, "config.scoped_edit", json!({"param": "label", "expression": "B", "scope": {"mode": "all_configurations"}}));
    assert_eq!(s.doc.text_param("label").unwrap().text, "B");
    assert_eq!(listed(&mut s), json!(["param:H"]));
}
