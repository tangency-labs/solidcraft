use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceStudyParams, ToleranceStudyReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request(requirement: &Value) -> Value {
    json!({
        "variables": [{"name": "Bore", "nominal": 10, "plus": 0.03, "minus": 0}, {"name": "Pin", "nominal": 10, "tolerance": 0.01}],
        "closing_dimensions": [{
            "name": "Play",
            "equation": {"kind": "linear", "terms": [{"variable": "Bore"}, {"variable": "Pin", "coefficient": -1}]},
            "requirement": requirement
        }]
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceStudyParams>(), &["closing_dimensions", "planning_factor", "shared_effects", "variables"]);
}

#[test]
fn tolerance_study_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceStudyReply>();
    let schema = schema.as_value();
    for requirement in [json!({"min": 0, "max": 0.03}), json!({"min": -1}), json!(null)] {
        let r = session_at(ParamCheck::Warn).execute("tolerance.study.evaluate", &request(&requirement)).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &request(&requirement)).unwrap();
    }
    // Every kind of process, and a spread with and without failure rates.
    for (requirement, process) in [
        (json!({"min": 0}), json!({"kind": "normal", "sigma": 0.003})),
        (json!(null), json!({"kind": "bounded", "shape": "uniform", "min": 9.99})),
        (json!({"max": 1}), json!({"kind": "limits_only"})),
    ] {
        let mut p = request(&requirement);
        p["variables"][0]["process"] = process;
        p["variables"][1]["process"] = json!({"kind": "normal"});
        let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
        assert!(r["closing_dimensions"][0]["spread"].is_object(), "{r}");
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    }
    let mut together = request(&json!({"min": 0}));
    for i in 0..2 {
        together["variables"][i]["process"] = json!({"kind": "normal"});
    }
    together["shared_effects"] = json!([{"name": "Setup", "sigma": 0.002, "acts_on": [{"variable": "Bore"}, {"variable": "Pin", "factor": -1}]}]);
    together["variables"][0]["process"]["drift"] = json!(0.001);
    together["variables"][1]["process"]["shift_share"] = json!(0.25);
    together["planning_factor"] = json!(1.5);
    let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &together).unwrap();
    assert!(r["closing_dimensions"][0]["planning"].is_object(), "{r}");
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    let mut misspelt = request(&json!({"min": 0}));
    misspelt["unit"] = json!("mm");
    let r = session_at(ParamCheck::Warn).execute("tolerance.study.evaluate", &misspelt).unwrap();
    assert!(r["param_warnings"][0].as_str().unwrap().contains("unit"), "{r}");
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &misspelt).is_err());
}
