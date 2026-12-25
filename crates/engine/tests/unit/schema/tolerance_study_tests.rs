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
    assert_keys(input_schema_for::<ToleranceStudyParams>(), &["closing_dimensions", "variables"]);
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
    let mut misspelt = request(&json!({"min": 0}));
    misspelt["unit"] = json!("mm");
    let r = session_at(ParamCheck::Warn).execute("tolerance.study.evaluate", &misspelt).unwrap();
    assert!(r["param_warnings"][0].as_str().unwrap().contains("unit"), "{r}");
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &misspelt).is_err());
}
