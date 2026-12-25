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

/// A chain's own fields, with a limit it cannot prove, keep to the schema as well.
#[test]
fn a_chain_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceStudyReply>();
    let schema = schema.as_value();
    let (mut variables, mut links) = (vec![json!({"name": "Arm", "nominal": 10, "tolerance": 0.1})], Vec::new());
    for i in 0..24 {
        variables.push(json!({"name": format!("Turn {i}"), "nominal": 0, "tolerance": 60, "unit": "deg"}));
        links.push(json!({"kind": "turn", "variable": format!("Turn {i}")}));
        links.push(json!({"kind": "shift", "variable": "Arm", "axis": [1, 0, 0]}));
    }
    let request = json!({
        "variables": variables,
        "closing_dimensions": [
            {"name": "Reach", "equation": {"kind": "chain", "links": links, "measure": {"kind": "distance"}}, "requirement": {"max": 100}},
            {
                "name": "x",
                "equation": {"kind": "chain", "links": links, "measure": {"kind": "along", "direction": [1, 0, 0]}},
                "requirement": {"min": -242.3}
            }
        ]
    });
    let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &request).unwrap();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    let [reach, x] = r["closing_dimensions"].as_array().unwrap().as_slice() else { panic!("{r}") };
    assert!(reach["violations"][0].is_object() && x["undecided"][0].is_object() && x["reached"].is_object(), "{r}");
    let mut misspelt = request;
    misspelt["closing_dimensions"][0]["equation"]["measure"] = json!({"kind": "distance", "direction": [1, 0, 0]});
    assert!(session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &misspelt).is_err());
}
