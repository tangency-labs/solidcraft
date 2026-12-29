//! The option that leaves construction geometry out of the degrees of freedom (#28954).

use serde_json::json;

use crate::scenario::Harness;

/// A placed 20 x 10 rectangle with a construction line whose far end is loose.
fn sketch_with_a_loose_aid() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app
        .run("sketch.line", json!({"points": [[0, 0], [20, 0], [20, 10], [0, 10]], "closed": true, "ids": ["a", "b", "c", "d"], "infer": false}))
        .unwrap();
    for (id, p) in [
        ("sketch.constraint.horizontal_vertical", json!({"line": "a"})),
        ("sketch.constraint.horizontal_vertical", json!({"line": "b"})),
        ("sketch.constraint.horizontal_vertical", json!({"line": "c"})),
        ("sketch.constraint.horizontal_vertical", json!({"line": "d"})),
        ("sketch.dimension", json!({"entities": ["a"], "value": 20})),
        ("sketch.dimension", json!({"entities": ["b"], "value": 10})),
        ("sketch.constraint.coincident", json!({"a": "a.start", "b": "origin"})),
        ("sketch.line", json!({"points": ["c.start", [31, 22]], "ids": ["aid"], "construction": true, "infer": false})),
    ] {
        h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    h.frames(3);
    h
}

fn panel_status(h: &Harness) -> String {
    crate::sketch_palette::shared_presentation(&h.app).and_then(|p| p.status).expect("the sketch panel")
}

/// The status bar's words for the open sketch.
fn bar(h: &Harness) -> crate::status_bar::SketchState {
    crate::status_bar::describe_contents(&h.app).sketch.expect("an open sketch")
}

#[test]
fn the_option_leaves_construction_geometry_out_of_the_panel_the_status_bar_and_the_report() {
    use crate::status_bar::SketchState;
    let mut h = sketch_with_a_loose_aid();
    assert!(!h.app.preferences.sketch_dof_without_construction, "off unless turned on");
    h.step(&json!({"start": "sketch.inspect"})).unwrap();
    h.frames(3);
    let row = |id: &str| crate::scenario::rect_of(&format!("dialog:table:sketch_loose:Curve:{id} (line)")).is_some();
    assert_eq!(panel_status(&h), "2 degrees of freedom left");
    assert_eq!(bar(&h), SketchState::Under(2));
    assert!(row("aid"), "the loose construction line is listed");
    let before = h.app.session.doc.to_json();

    h.app.preferences.sketch_dof_without_construction = true;
    h.frames(3);
    assert_eq!(panel_status(&h), "Fully constrained");
    assert_eq!(bar(&h), SketchState::Full);
    assert!(!row("aid"), "and no longer listed");
    assert_eq!(h.app.session.doc.to_json(), before, "the design is the same");

    // What can still move the drawing counts as before.
    h.app.run("sketch.line", json!({"points": [[40, 0], [50, 3]], "ids": ["free"], "infer": false})).unwrap();
    h.frames(3);
    assert_eq!(panel_status(&h), "4 degrees of freedom left");
    assert_eq!(bar(&h), SketchState::Under(4));
    assert!(row("free") && !row("aid"));
}

/// Whether the report's window lists curve `id`.
fn listed(id: &str) -> bool {
    crate::scenario::rect_of(&format!("dialog:table:sketch_loose:Curve:{id} (line)")).is_some()
}

/// A report of one sketch stays open while another is drawn: both counts are kept, so neither is
/// solved again each frame.
#[test]
fn an_open_report_and_the_open_sketch_each_keep_their_count() {
    let mut h = sketch_with_a_loose_aid();
    h.app.preferences.sketch_dof_without_construction = true;
    h.step(&json!({"start": "sketch.inspect"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XZ"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [9, 4]], "ids": ["other"], "construction": true, "infer": false})).unwrap();
    h.frames(4);
    assert!(h.app.sketch_report.is_some(), "the report is still open");
    assert_eq!(super::counted(), 2, "one count for each sketch");
    h.frames(4);
    assert_eq!(super::counted(), 2);
}

/// A report opened with no sketch open reads the one opened next, and leaves out what the panel does.
#[test]
fn a_report_opened_first_follows_the_option_in_the_sketch_opened_next() {
    let mut h = sketch_with_a_loose_aid();
    let id = h.app.session.active_sketch.unwrap();
    h.app.preferences.sketch_dof_without_construction = true;
    h.app.run("sketch.finish", json!({})).unwrap();
    crate::sketch_report::open(&mut h.app);
    h.app.run("sketch.edit", json!({"sketch": id})).unwrap();
    h.app.run("sketch.line", json!({"points": [[40, 0], [50, 3]], "ids": ["free"], "infer": false})).unwrap();
    h.frames(3);
    assert!(listed("free") && !listed("aid"));
}

/// A sketch that no longer solves keeps its whole list, as it shows its whole count: the window
/// never says that everything is constrained there.
#[test]
fn a_sketch_that_does_not_solve_keeps_its_whole_list() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut run = |id: &str, p: serde_json::Value| h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("parameters.add", json!({"name": "far", "expression": "10 mm"}));
    run("sketch.create", json!({"plane": "XY", "name": "Guide"}));
    run("sketch.line", json!({"points": [[10, -30], [10, 30]], "ids": ["guide"], "connect": false}));
    run("sketch.constraint.horizontal_vertical", json!({"line": "guide", "mode": "vertical"}));
    run("sketch.dimension", json!({"entities": ["origin", "guide.start"], "type": "horizontal", "value": "far"}));
    run("sketch.finish", json!({}));
    let id = run("sketch.create", json!({"plane": "XY", "name": "Reach"}))["sketch"].as_u64().unwrap();
    let linked = run("sketch.project", json!({"refs": [{"sketch": "Guide", "curve": "guide"}]}));
    let linked = linked["links"][0]["curves"][0].as_str().unwrap().to_string();
    run("sketch.line", json!({"points": [[0, 0], [10, -(44.0_f64).sqrt()]], "ids": ["aid"], "construction": true}));
    run("sketch.dimension", json!({"entities": ["aid"], "value": 12}));
    run("sketch.constraint.coincident", json!({"a": "aid.end", "b": linked}));
    h.app.preferences.sketch_dof_without_construction = true;
    h.step(&json!({"start": "sketch.inspect"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(3);
    let solves = |h: &Harness| crate::open_meshing::session_world(&h.app.session).sketch(id).unwrap().report.ok();
    assert!(solves(&h) && !listed("aid"), "left out while the sketch solves");
    // The guide moves out of the 12 mm line's reach.
    h.app.run("parameters.change", json!({"name": "far", "expression": "20 mm"})).unwrap();
    h.frames(3);
    assert!(!solves(&h) && listed("aid"));
}
