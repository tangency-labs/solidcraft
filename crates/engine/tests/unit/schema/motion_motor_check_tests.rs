use serde_json::json;

use super::{MotorCheckParams, MotorCheckResult};
use crate::schema::tests::assert_keys;
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<MotorCheckParams>(), &["axes", "duty_period", "format", "include_samples", "output_path", "simulation", "supply"]);
}

fn reads(p: serde_json::Value) -> bool {
    serde_json::from_value::<MotorCheckParams>(p).is_ok()
}

#[test]
fn the_parameters_read_what_the_handler_takes() {
    let with = |key: &str, value: serde_json::Value| {
        let mut p = json!({"simulation": {"duration": 1}, "axes": [{"joint": "Hinge", "motor": {}}], "supply": {}});
        p[key] = value;
        p
    };
    assert!(reads(with("duty_period", json!(2))));
    assert!(reads(with("supply", json!({"voltage": 24, "peak_current": 6, "continuous_current": 4, "accepts_regeneration": false}))));
    assert!(reads(with(
        "axes",
        json!([{"joint": 3, "index": 1, "source": "motor", "load_includes_rotor_inertia": true,
                "motor": {"name": "M1", "occurrence": "Motor", "torque_constant": 0.1, "back_emf_constant": 0.1, "resistance": 2,
                          "rotor_inertia": 10, "peak_current": 8, "continuous_current": 3},
                "transmission": {"ratio": 5, "lead": 2, "reversed": true, "efficiency": 0.9},
                "converter": {"max_duty": 0.95, "efficiency": 0.9, "standing_loss": 1}}])
    )));
    // What is missing or wrong.
    assert!(!reads(json!({"axes": [], "supply": {}})));
    assert!(!reads(json!({"simulation": {"duration": 1}, "supply": {}})));
    assert!(!reads(json!({"simulation": {"duration": 1}, "axes": []})));
    assert!(!reads(with("axes", json!([{"motor": {}}]))));
    assert!(!reads(with("axes", json!([{"joint": "Hinge"}]))));
    assert!(!reads(with("axes", json!([{"joint": "Hinge", "motor": {"kt": 0.1}}]))));
    assert!(!reads(with("axes", json!([{"joint": "Hinge", "motor": {}, "source": "spring"}]))));
    assert!(!reads(with("supply", json!({"volts": 12}))));
    assert!(!reads(with("format", json!("xlsx"))));
    assert!(!reads(with("include_samples", json!("yes"))));
    assert!(!reads(with("watts", json!(1))));
}

#[test]
fn the_output_schema_names_the_documented_fields() {
    let text = output_schema_for::<MotorCheckResult>().as_value().to_string();
    for key in [
        "feasible",
        "within_continuous",
        "first_infeasible",
        "available_torque_nm",
        "copper_loss_w",
        "driving_work_j",
        "braking_work_j",
        "average_loss_w",
        "duty_period_s",
        "overloads",
        "regeneration",
        "rejected_j",
        "assumptions",
        "unchecked",
    ] {
        assert!(text.contains(&format!("\"{key}\"")), "{key}");
    }
}
