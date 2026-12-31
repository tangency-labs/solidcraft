use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceSimulationParams, ToleranceSimulationReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request() -> Value {
    json!({
        "definition": {
            "variables": [{
                "id": "bore",
                "nominal": {"expression": "10 mm"},
                "limits": {"sizes": {"lower": "9.97 mm", "upper": "10.03 mm"}},
                "process": {"bounded": {"lower": "9.97 mm", "upper": "10.02 mm"}}
            }],
            "measures": [{"id": "size", "equation": {"linear": [{"variable": "bore", "factor": 1}]}}]
        },
        "trials": 100
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceSimulationParams>(), &["confidence", "definition", "seed", "trials"]);
}

#[test]
fn tolerance_simulation_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceSimulationReply>();
    let schema = schema.as_value();
    let mut judged = request();
    judged["definition"]["measures"][0]["requirement"] = json!({"lower": "9.98 mm"});
    judged["definition"]["default_process"] = json!({"from_limits": {"shape": "triangular"}});
    judged["definition"]["variables"][0]["draw_number"] = json!(7);
    judged["seed"] = json!(0);
    judged["confidence"] = json!(0.99);
    for p in [request(), judged] {
        let r = session_at(ParamCheck::Strict).execute("tolerance.study.simulate", &p).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    }
    // As in `tolerance.study.evaluate`, a field nobody reads is refused at every level.
    let mut misspelt = request();
    misspelt["trails"] = json!(5);
    for level in ParamCheck::ALL {
        assert!(session_at(level).execute("tolerance.study.simulate", &misspelt).unwrap_err().to_string().contains("trails"));
    }
}
