use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceStudyTemperatureParams, ToleranceStudyTemperatureReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

const CMD: &str = "tolerance.study.temperature";

fn request(requirement: &Value) -> Value {
    json!({
        "variables": [
            {"name": "Bore", "nominal": 10, "tolerance": 0.01, "expansion": {"per_k": 0.000012, "note": "supplier sheet"}},
            {"name": "Pin", "nominal": 10, "tolerance": 0.01, "expansion": "none"}
        ],
        "closing_dimensions": [{
            "name": "Play",
            "equation": {"kind": "linear", "terms": [{"variable": "Bore"}, {"variable": "Pin", "coefficient": -1}]},
            "requirement": requirement
        }],
        "reference_temperature": {"value": 73.4, "unit": "F"},
        "temperature": {"value": 313.15, "unit": "K"},
        "other_temperatures": [{"variables": ["Bore"], "temperature": {"from": -20, "to": 60, "unit": "C"}}]
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<ToleranceStudyTemperatureParams>(),
        &["closing_dimensions", "other_temperatures", "reference_temperature", "temperature", "variables"],
    );
}

#[test]
fn tolerance_study_temperature_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceStudyTemperatureReply>();
    let schema = schema.as_value();
    for requirement in [json!({"min": 0, "max": 0.001}), json!({"min": -1}), json!(null)] {
        let r = session_at(ParamCheck::Warn).execute(CMD, &request(&requirement)).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        session_at(ParamCheck::Strict).execute(CMD, &request(&requirement)).unwrap();
    }
}
