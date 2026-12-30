use serde_json::json;

use super::{FindMotionDelayParams, FoundMotionDelay, MotionTiming, MotionTimingParams, Mover, Schedule};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<MotionTimingParams>(),
        &["against", "basis", "budget_s", "clearance", "exclude_pairs", "gap_tolerance", "movers", "release", "sample_step", "schedules"],
    );
    assert_keys(
        input_schema_for::<FindMotionDelayParams>(),
        &[
            "against",
            "budget_s",
            "clearance",
            "delayed",
            "exclude_pairs",
            "from",
            "gap_tolerance",
            "movers",
            "release",
            "sample_step",
            "step",
            "timing",
            "to",
        ],
    );
    let read = serde_json::from_value::<Mover>;
    assert!(read(json!({"name": "guard", "joint": "Hinge", "values": [90], "within": [0, 95], "durations": [2]})).is_ok());
    assert!(read(json!({"name": "guard", "joint": ["Hinge"]})).is_err() && read(json!({"name": "guard", "speed": 2})).is_err());
    let schedule = json!({"timing": [{"mover": "guard", "park_at": 90}, {"mover": "slide", "after": "guard", "dwell": [1]}]});
    assert_eq!(serde_json::from_value::<Schedule>(schedule).unwrap().timing.len(), 2);
}

/// A schedule with something in every key it may have, and one with nothing it can do without.
fn schedules() -> [serde_json::Value; 2] {
    let moved = json!({"position": [0, 0, 1], "axis": [0, 0, 1], "angle_deg": 0, "matrix": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 1]]});
    let full = json!({
        "name": "together", "result": "blocked", "rejected": "`guard` cannot be parked there", "duration": 4.0,
        "blocked_by": {
            "at": 1.6, "clear_to": 1.59, "a": "Block", "b": "Shield", "movers": ["slide", "guard"], "joint": {"id": 1, "name": "Rail"},
            "exact": true, "reason": "Block runs into Shield after 1.59 s",
            "pose": {"at": 1.6, "joints": [{"id": 1, "name": "Rail", "values": [8.0]}], "occurrences": [{"id": 2, "name": "Slide:1", "moved": moved}]}
        },
        "intervals": [{"from": 0.0, "to": 4.0, "moving": [{"mover": "slide", "leg": 1}], "result": "sampled", "sample_step": 0.1, "min_clearance": 1.0}],
        "min_clearance": {"distance": 2.0, "at_least": 0.0, "a": "Block", "b": "Shield", "at": 1.0, "from": [0.0, 0.0, 0.0], "to": [1.0, 0.0, 0.0], "exact": true},
        "unsettled": [{"from": 0.0, "to": 1.0, "a": "Block", "b": "Sheet", "joint": {"id": 1, "name": "Ball"}, "reason": "not known"}],
        "unsettled_more": 3, "unchecked": [{"a": "Block", "b": "Sheet", "reason": "could not be measured at 2 of 2 positions"}],
        "conditions": [{"mover": "guard", "joint": {"id": 1, "name": "Rail"}, "value": 20.0, "unit": "mm", "reason": "Rail is locked"}]
    });
    let least = json!({
        "name": "", "result": "free", "duration": 0.0, "blocked_by": null, "intervals": [], "min_clearance": null, "unsettled": []
    });
    [full, least]
}

#[test]
fn the_replies_are_as_their_output_schemas_say() {
    let schema = output_schema_for::<MotionTiming>();
    let schema = schema.as_value();
    let mover = json!({"name": "guard", "occurrences": [{"id": 2, "name": "Guard:1"}], "joint": {"id": 1, "name": "Rail"}, "kept_joints": [], "followed": true});
    let full = json!({
        "schedules": schedules(), "holds": true, "movers": [mover], "released_joints": [{"id": 2, "name": "Latch"}],
        "intended": [{"a": "Pin", "b": "Door", "reason": "pressed in"}], "checked": "", "basis": "mt1-0", "measurements": 12, "elapsed_ms": 1.5
    });
    assert!(conforms(schema, schema, &full), "{full} doesn't match {schema}");
    let least = json!({"schedules": [], "movers": [], "checked": "", "basis": null, "measurements": 0, "elapsed_ms": 0.0});
    assert!(conforms(schema, schema, &least), "{least} doesn't match {schema}");

    let schema = output_schema_for::<FoundMotionDelay>();
    let schema = schema.as_value();
    let [_, free] = schedules();
    let found = json!({
        "result": "found", "earliest": 0.8, "free": [[0.8, 1.0]], "tried": [{"start": 0.7, "result": "blocked", "at": 2.3, "a": "Block", "b": "Shield"}],
        "not_tried": 2, "schedule": free, "movers": [mover], "released_joints": [{"id": 2, "name": "Latch"}],
        "intended": [{"a": "Pin", "b": "Door", "reason": "pressed in"}], "checked": "", "measurements": 12, "elapsed_ms": 1.5
    });
    assert!(conforms(schema, schema, &found), "{found} doesn't match {schema}");
    let none = json!({
        "result": "undecided", "earliest": null, "free": [], "tried": [], "schedule": null, "movers": [], "checked": "", "measurements": 0, "elapsed_ms": 0.0
    });
    assert!(conforms(schema, schema, &none), "{none} doesn't match {schema}");
}
