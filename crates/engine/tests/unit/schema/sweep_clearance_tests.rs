use serde_json::json;

use super::{SweepClearance, SweepClearanceParams, SweepPair, UncheckedPair};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<SweepClearanceParams>(),
        &[
            "against",
            "bodies",
            "clearance",
            "contact_tolerance",
            "direction",
            "from",
            "gap_tolerance",
            "ignore_after_contact",
            "joint",
            "occurrence",
            "step",
            "to",
        ],
    );
}

/// A reply with a pair that was never measured (`null` distances and contact) matches the output
/// schema, as one with a measured pair does.
#[test]
fn a_sweep_replies_as_its_output_schema_says() {
    let schema = output_schema_for::<SweepClearance>();
    let schema = schema.as_value();
    let reply = SweepClearance {
        intended: Vec::new(),
        not_checked: vec!["A2".into()],
        pairs: vec![
            SweepPair {
                a: "A".into(),
                b: "B".into(),
                min_clearance: Some(0.0),
                at: Some(10.0),
                from: Some([10.0, 5.0, 5.0]),
                to: Some([15.0, 5.0, 5.0]),
                overlap_intervals: vec![[15.0, 25.0]],
                first_contact: Some(10.5),
                unchecked_steps: 0,
                min_clearance_at_least: Some(0.0),
                min_clearance_at_most: Some(0.02),
                too_close: Some(vec![[10.0, 30.0]]),
                certain: Some(true),
                uncertain: None,
                exact: Some(false),
            },
            SweepPair {
                a: "A".into(),
                b: "C".into(),
                min_clearance: None,
                at: None,
                from: None,
                to: None,
                overlap_intervals: Vec::new(),
                first_contact: None,
                unchecked_steps: 7,
                min_clearance_at_least: None,
                min_clearance_at_most: None,
                too_close: Some(Vec::new()),
                certain: Some(false),
                uncertain: Some("some positions could not be measured".into()),
                exact: Some(false),
            },
        ],
        steps: 7,
        pairs_tested: 2,
        pairs_culled: 1,
        measurements: 14,
        refinement_truncated: false,
        elapsed_ms: 1.0,
        sampling: "Measured only at the 7 positions tried, at most 5 mm apart.".into(),
        certain: Some(false),
        unchecked: Some(vec![UncheckedPair { a: "A".into(), b: "C".into(), reason: "could not be measured at 7 of 7 positions".into() }]),
        param_warnings: Vec::new(),
    };
    let v = serde_json::to_value(&reply).unwrap();
    assert!(conforms(schema, schema, &v), "{v} doesn't match {schema}");
    assert!(v["pairs"][1]["first_contact"].is_null(), "{v}");
}

#[test]
fn the_contract_refuses_what_the_handler_refuses() {
    use crate::schema::ParamCheck;
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    for p in [
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": 0, "to": 1, "step": 0}),
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": "0", "to": 1, "step": 1}),
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "clearance": -1}),
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "contact_tolerance": 0}),
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "gap_tolerance": 0}),
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "ignore_after_contact": [[1, 2]]}),
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "nope": 1}),
        json!({"occurrence": "A", "direction": [1, 0, 0], "from": 0, "to": 1, "step": 1, "bodies": 1}),
        json!({"direction": [1, 0, 0], "from": 0, "to": 1, "step": 1}),
    ] {
        assert!(s.execute("inspect.sweep_clearance", &p).is_err(), "{p}");
    }
}
