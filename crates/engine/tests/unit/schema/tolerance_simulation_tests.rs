use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceSimulationParams, ToleranceSimulationReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request() -> Value {
    json!({
        "variables": [{"name": "Bore", "nominal": 10, "tolerance": 0.03, "process": {"kind": "bounded", "lower": 9.97, "upper": 10.02}}],
        "closing_dimensions": [{"name": "Size", "equation": {"kind": "linear", "terms": [{"variable": "Bore"}]}}],
        "trials": 100
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<ToleranceSimulationParams>(),
        &["closing_dimensions", "confidence", "default_process", "seed", "shared_effects", "trials", "variables"],
    );
}

#[test]
fn tolerance_simulation_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceSimulationReply>();
    let schema = schema.as_value();
    let mut judged = request();
    judged["closing_dimensions"][0]["requirement"] = json!({"min": 9.98});
    judged["default_process"] = json!({"kind": "from_limits", "shape": "triangular"});
    judged["seed"] = json!(0);
    judged["confidence"] = json!(0.99);
    for p in [request(), judged] {
        let r = session_at(ParamCheck::Strict).execute("tolerance.study.simulate", &p).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    }
    let mut misspelt = request();
    misspelt["trails"] = json!(5);
    let r = session_at(ParamCheck::Warn).execute("tolerance.study.simulate", &misspelt).unwrap();
    assert!(r["param_warnings"][0].as_str().unwrap().contains("trails"), "{r}");
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(session_at(ParamCheck::Strict).execute("tolerance.study.simulate", &misspelt).is_err());
}
