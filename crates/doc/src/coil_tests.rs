use serde_json::{Value, json};

use crate::FeatureKind;

fn kind(v: Value) -> FeatureKind {
    serde_json::from_value(v).unwrap()
}

#[test]
fn an_old_coil_saves_unchanged() {
    let old = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "diameter": "40",
        "pitch": "8",
        "turns": "4",
        "section_size": "3",
        "section": "circular",
        "operation": "new_body"
    });
    assert_eq!(serde_json::to_value(kind(old.clone())).unwrap(), old);
}

#[test]
fn a_coil_cut_square_saves_its_end_cut() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "diameter": "20",
        "pitch": "7",
        "turns": "4",
        "section_size": "2",
        "section": "circular",
        "end_cut": "square",
        "operation": "new_body"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}

#[test]
fn a_coil_from_a_sketch_saves_its_sketch_and_profiles() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "sketch": 7,
        "profiles": {"type": "indices", "indices": [0]},
        "pitch": "8",
        "turns": "4",
        "section": "circular",
        "operation": "new_body"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}

#[test]
fn all_profiles_are_omitted() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "sketch": 7,
        "pitch": "8",
        "turns": "4",
        "section": "circular",
        "operation": "new_body"
    });
    let saved = serde_json::to_value(kind(v.clone())).unwrap();
    assert_eq!(saved, v);
    assert!(saved.get("profiles").is_none());
}

#[test]
fn a_triangle_coil_from_an_end_face_saves_without_a_diameter() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "axis_ref": {"type": "model", "geo": {"type": "face", "at": [5.0, 5.0, 40.0]}},
        "pitch": "8",
        "turns": "3",
        "section_size": "2",
        "section": "triangle",
        "operation": "cut"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}

/// #38634: a triangle pointing outward is its own section value; one pointing at the axis is saved
/// as it always was (`a_triangle_coil_from_an_end_face_saves_without_a_diameter`).
#[test]
fn a_triangle_coil_pointing_outward_saves_its_section() {
    let v = json!({
        "type": "coil",
        "base": [0.0, 0.0, 0.0],
        "axis": [0.0, 0.0, 1.0],
        "diameter": "8",
        "pitch": "3",
        "turns": "10",
        "section_size": "2",
        "section": "triangle_outward",
        "position": 1,
        "operation": "join"
    });
    assert_eq!(serde_json::to_value(kind(v.clone())).unwrap(), v);
}
