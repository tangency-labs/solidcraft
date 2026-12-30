use serde_json::json;

use super::{FindRemovalPathParams, FoundRemovalPath, RemovalPath, RemovalPathParams, Waypoint};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<RemovalPathParams>(),
        &["against", "basis", "budget_s", "clearance", "exclude_pairs", "gap_tolerance", "occurrences", "release", "reverse", "route"],
    );
    assert_keys(
        input_schema_for::<FindRemovalPathParams>(),
        &["against", "budget_s", "clearance", "exclude_pairs", "gap_tolerance", "legs", "max_legs", "occurrences", "out", "release"],
    );
    let point: Waypoint = serde_json::from_value(json!({"turn": -90, "axis": [0, 0, 1], "pivot": [1, 2, 3], "frame": "Rod"})).unwrap();
    assert!(point.turn == Some(-90.0) && point.slide.is_none());
}

/// A reply with something in every key it may have, and one with nothing it can do without, match the
/// output schema.
#[test]
fn a_check_replies_as_its_output_schema_says() {
    let schema = output_schema_for::<RemovalPath>();
    let schema = schema.as_value();
    let moved = json!({"position": [0, 0, 1], "axis": [0, 0, 1], "angle_deg": 0, "matrix": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 1]]});
    let full = json!({
        "result": "blocked", "occurrences": [{"id": 2, "name": "Rod"}], "reversed": false,
        "blocked_by": {"leg": 2, "at": 4.0, "clear_to": 3.99, "travelled": 3.99, "unit": "mm", "a": "Bar", "b": "Left", "exact": true, "reason": "Bar runs into Left"},
        "unsettled": [
            {"leg": 1, "from": 0.0, "to": 90.0, "unit": "degrees", "a": "Bar", "b": "Sheet", "reason": "not measured"},
            {"leg": 1, "from": 0.0, "to": 90.0, "unit": "degrees", "joint": {"id": 1, "name": "Ball"}, "reason": "not known"}
        ],
        "unsettled_more": 3, "unchecked": [{"a": "Bar", "b": "Sheet", "reason": "could not be measured at 2 of 2 positions"}],
        "min_clearance": {"distance": 2.0, "at_least": 1.99, "a": "Bar", "b": "Left", "leg": 1, "at": 1.0, "unit": "degrees", "from": [0.0, 0.0, 0.0], "to": [1.0, 0.0, 0.0], "exact": true},
        "legs": [
            {"leg": 1, "length": 90.0, "unit": "degrees", "result": "undecided", "min_clearance": 2.0, "moved": moved},
            {"leg": 2, "length": 16.0, "unit": "mm", "result": "blocked", "moved": moved},
            {"leg": 3, "length": 16.0, "unit": "mm", "result": "not_played", "moved": moved}
        ],
        "kept_joints": [{"id": 1, "name": "Ball"}], "released_joints": [{"id": 2, "name": "Rail"}],
        "checked": "Followed between the ends.", "basis": "rp1-0", "measurements": 12, "elapsed_ms": 1.5
    });
    assert!(conforms(schema, schema, &full), "{full} doesn't match {schema}");
    let least = json!({
        "result": "unchanged", "occurrences": [], "reversed": true, "blocked_by": null, "unsettled": [], "min_clearance": null,
        "checked": "", "basis": null, "measurements": 0, "elapsed_ms": 0.0
    });
    assert!(conforms(schema, schema, &least), "{least} doesn't match {schema}");
}

#[test]
fn a_search_replies_as_its_output_schema_says() {
    let schema = output_schema_for::<FoundRemovalPath>();
    let schema = schema.as_value();
    for (result, route) in [("found", json!([{"turn": 90, "axis": [0, 0, 1], "frame": "Rod"}, {"move": [0, 0, -16]}])), ("undecided", json!(null))] {
        let mut reply = json!({
            "result": result, "occurrences": [{"id": 2, "name": "Rod"}], "route": route, "min_clearance": null, "legs_checked": 5,
            "legs_blocked": 1, "legs_unsettled": 0, "checked": "", "measurements": 12, "elapsed_ms": 1.5
        });
        assert!(conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
        reply["intended"] = json!([{"a": "Bar", "b": "Left", "reason": "a press fit"}]);
        assert!(conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
    }
}
