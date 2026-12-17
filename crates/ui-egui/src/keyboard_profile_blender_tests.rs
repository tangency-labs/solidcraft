//! #26220: the Blender keyboard profile puts the view keys on the digits.

use serde_json::json;

use crate::scenario::Harness;

#[test]
fn blender_profile_puts_the_views_on_the_digits() {
    let mut h = Harness::new();
    h.app.preferences.keyboard_profile = "blender".into();
    for (key, id) in [
        ("1", "view.front"),
        ("3", "view.right"),
        ("7", "view.top"),
        ("Ctrl+1", "view.back"),
        ("Ctrl+3", "view.left"),
        ("Ctrl+7", "view.bottom"),
        ("5", "view.perspective"),
        ("0", "view.home"),
        ("Period", "view.fit"),
        ("Shift+7", "view.normal_to"),
    ] {
        let key = crate::keymap::canonical_key(key).unwrap();
        // `commands_for`: Normal to Selection is disabled until something is selected.
        assert_eq!(crate::keymap::commands_for(&h.app, &key), [id], "{key}");
    }
    let before = h.app.ui.perspective;
    h.step(&json!({"key": "5"})).unwrap();
    h.settle();
    assert_ne!(h.app.ui.perspective, before, "5 switches perspective and orthographic");
}

/// A size typed while drawing keeps its digits: they don't turn the view.
#[test]
fn blender_profile_leaves_typed_sizes_alone() {
    let mut h = Harness::new();
    h.app.preferences.keyboard_profile = "blender".into();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.start("sketch.line");
    h.settle();
    h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
    h.step(&json!({"move": {"sketch": [20, 7]}})).unwrap();
    h.settle();
    let before = h.app.ui.perspective;
    for key in ["5", "0"] {
        h.step(&json!({"key": key})).unwrap();
        h.step(&json!({"text": key})).unwrap();
        h.settle();
    }
    assert_eq!(h.app.ui.perspective, before, "the 5 is part of the length");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let typed: Vec<f64> = sketch.constraints.iter().filter_map(|c| c.kind.value()).collect();
    assert_eq!(typed, [50.0], "the typed digits set the line's length");
}
