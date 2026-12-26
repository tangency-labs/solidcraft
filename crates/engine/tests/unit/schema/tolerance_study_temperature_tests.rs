use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceStudyTemperatureParams, ToleranceStudyTemperatureReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

const CMD: &str = "tolerance.study.temperature";

fn request(requirement: &Value) -> Value {
    let limits = json!({"deviations": {"lower": "-0.01 mm", "upper": "0.01 mm"}});
    json!({
        "definition": {
            "name": "Pin",
            "variables": [
                {"id": "bore", "nominal": {"expression": "10 mm"}, "limits": limits, "expansion": {"per_k": 0.000012, "note": "supplier sheet"}},
                {"id": "pin", "nominal": {"expression": "10 mm"}, "limits": limits, "expansion": "none"}
            ],
            "measures": [{
                "id": "play",
                "equation": {"linear": [{"variable": "bore", "factor": 1}, {"variable": "pin", "factor": -1}]},
                "requirement": requirement,
                "reading": "diametral"
            }],
            "reference_temperature": {"value": 73.4, "unit": "F"}
        },
        "case": {
            "temperature": {"value": 313.15, "unit": "K"},
            "other_temperatures": [{"variables": ["bore"], "temperature": {"from": -20, "to": 60, "unit": "C"}}]
        }
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceStudyTemperatureParams>(), &["case", "definition"]);
}

#[test]
fn tolerance_study_temperature_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceStudyTemperatureReply>();
    let schema = schema.as_value();
    for requirement in [json!({"lower": "0 mm", "upper": "0.001 mm"}), json!({"lower": "-1 mm"}), json!(null)] {
        let r = session_at(ParamCheck::Warn).execute(CMD, &request(&requirement)).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        session_at(ParamCheck::Strict).execute(CMD, &request(&requirement)).unwrap();
    }
}
