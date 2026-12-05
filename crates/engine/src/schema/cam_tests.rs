use serde_json::json;

use super::{CamParams, CamResult};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<CamParams>(),
        &["base_radius", "bore_diameter", "fit_tolerance", "name", "offset", "plane", "roller_radius", "samples_per_stage", "stages", "thickness"],
    );
}

#[test]
fn valid_cam_result_conforms_to_output_schema() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let r = s
        .execute(
            "solid.cam",
            &json!({
                "base_radius": 25.0,
                "roller_radius": 4.0,
                "thickness": 8.0,
                "bore_diameter": 10.0,
                "stages": [
                    {"law": "dwell", "sweep_deg": 90.0, "end_lift": 0.0},
                    {"law": "harmonic", "sweep_deg": 90.0, "end_lift": 10.0},
                    {"law": "dwell", "sweep_deg": 90.0, "end_lift": 10.0},
                    {"law": "harmonic", "sweep_deg": 90.0, "end_lift": 0.0}
                ]
            }),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<CamResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
}

#[test]
fn strict_refuses_unknown_keys_and_invalid_stages() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    for bad in [
        json!({
            "base_radius": 25.0,
            "stages": [{"law": "dwell", "sweep_deg": 360.0, "end_lift": 0.0}],
            "bogus": 1
        }),
        json!({
            "base_radius": 0.0,
            "stages": [{"law": "dwell", "sweep_deg": 360.0, "end_lift": 0.0}]
        }),
        json!({
            "base_radius": 25.0,
            "stages": [{"law": "parabolic", "sweep_deg": 360.0, "end_lift": 0.0}]
        }),
        json!({
            "base_radius": 25.0,
            "plane": "AB",
            "stages": [{"law": "dwell", "sweep_deg": 360.0, "end_lift": 0.0}]
        }),
    ] {
        assert!(s.execute("solid.cam", &bad).is_err(), "expected refusal for {bad}");
    }
}
