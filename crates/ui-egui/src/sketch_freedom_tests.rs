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
