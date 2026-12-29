use solidcraft_derive::json;

use super::StabilityParams;
use crate::schema::input_schema_for;
use crate::schema::tests::assert_keys;

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<StabilityParams>(), &["contacts", "payload", "samples", "study"]);
}

fn reads(p: serde_json::Value) -> bool {
    serde_json::from_value::<StabilityParams>(p).is_ok()
}

#[test]
fn the_parameters_read_what_the_handler_takes() {
    // Both contact forms, and every optional parameter.
    assert!(reads(json!({"contacts": [{"point": [0, 0, 0]}, {"occurrence": "Wheel FL", "point": [0, 0, -10]}]})));
    assert!(reads(json!({"contacts": [{"point": [0, 0, 0]}, {"point": [10, 0, 0]}], "study": "Swing", "samples": 10,
        "payload": {"mass_kg": 2, "occurrence": "Gripper", "point": [0, 0, 50]}})));
    assert!(reads(json!({"contacts": [{"point": [0, 0, 0]}, {"point": [10, 0, 0]}], "payload": {"mass_kg": 2, "point": [10, 0, 20]}})));
    // Contacts are required, and each needs its point.
    assert!(!reads(json!({})));
    assert!(!reads(json!({"contacts": [{"occurrence": "Wheel FL"}]})));
    assert!(!reads(json!({"contacts": [{"point": [0, 0, 0]}, {"point": [10, 0, 0]}], "wobble": true})));
}
