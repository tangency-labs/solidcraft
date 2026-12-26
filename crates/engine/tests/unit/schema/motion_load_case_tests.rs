use serde_json::json;

use super::{ExportFormat, LoadCaseParams, LoadCaseResult};
use crate::schema::tests::assert_keys;
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<LoadCaseParams>(),
        &["bolts", "format", "include_samples", "occurrence", "output_path", "rigid_joints", "simulation"],
    );
}

fn reads(p: serde_json::Value) -> bool {
    serde_json::from_value::<LoadCaseParams>(p).is_ok()
}

#[test]
fn the_parameters_read_what_the_handler_takes() {
    assert!(reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}})));
    assert!(reads(json!({"occurrence": 4, "simulation": {"duration": 1, "forces": [{"type": "load", "occurrence": "Arm", "force": [0, 0, 1]}]}})));
    assert!(reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "rigid_joints": [], "include_samples": true})));
    assert!(reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "rigid_joints": ["Weld", 3]})));
    assert!(reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "output_path": "case.csv", "format": "csv"})));
    assert!(reads(json!({
        "occurrence": "Arm", "simulation": {"duration": 1},
        "bolts": [{"interface": "Weld", "positions": [[0, 0, 0], [10, 0, 0]], "occurrences": ["Bolt 1"], "seat_tolerance": 0.5, "name": "flange"}]
    })));
    // What is missing or wrong.
    assert!(!reads(json!({"simulation": {"duration": 1}})));
    assert!(!reads(json!({"occurrence": "Arm"})));
    assert!(!reads(json!({"occurrence": "Arm", "simulation": {}})));
    assert!(!reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "format": "xml"})));
    assert!(!reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "newtons": 1})));
    assert!(!reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "bolts": [{"positions": [[0, 0, 0]]}]})));
    assert!(!reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "bolts": [{"interface": "W", "count": 4}]})));
    assert!(!reads(json!({"occurrence": "Arm", "simulation": {"duration": 1}, "include_samples": "yes"})));
    assert!(!reads(json!({"occurrence": ["Arm"], "simulation": {"duration": 1}})));
}

#[test]
fn the_export_formats_are_json_and_csv() {
    assert_eq!(serde_json::from_value::<ExportFormat>(json!("json")).ok(), Some(ExportFormat::Json));
    assert_eq!(serde_json::from_value::<ExportFormat>(json!("csv")).ok(), Some(ExportFormat::Csv));
    assert!(serde_json::from_value::<ExportFormat>(json!("xlsx")).is_err());
}

#[test]
fn the_output_schema_names_the_documented_fields() {
    let schema = output_schema_for::<LoadCaseResult>();
    let text = schema.as_value().to_string();
    for key in [
        "interfaces",
        "inertial",
        "bolt_groups",
        "balance",
        "peaks",
        "envelope",
        "max_force",
        "max_moment",
        "combined",
        "weight_n",
        "frame",
        "faces",
        "center_of_mass",
        "inertia_kg_mm2",
        "moving_joint",
        "rigid_cut",
        "applied_load",
    ] {
        assert!(text.contains(&format!("\"{key}\"")), "{key}");
    }
}
