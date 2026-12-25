use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceStudyParams, ToleranceStudyReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request(limits: &Value, requirement: &Value) -> Value {
    json!({"definition": {
        "name": "Pin in bore",
        "variables": [
            {"id": "bore", "name": "Bore", "nominal": {"expression": "10 mm"}, "limits": {"deviations": {"lower": "0 mm", "upper": "0.03 mm"}}},
            {"id": "pin", "nominal": {"expression": "10 mm"}, "limits": limits}
        ],
        "measures": [{
            "id": "play",
            "equation": {"linear": [{"variable": "bore", "factor": 1}, {"variable": "pin", "factor": -1}], "constant": "0 mm"},
            "requirement": requirement,
            "reading": "diametral"
        }]
    }})
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceStudyParams>(), &["definition"]);
}

#[test]
fn tolerance_study_replies_with_its_schema() {
    let (input, output) = (input_schema_for::<ToleranceStudyParams>(), output_schema_for::<ToleranceStudyReply>());
    let (input, output) = (input.as_value(), output.as_value());
    for limits in [json!("exact"), json!({"sizes": {"lower": "9.98 mm", "upper": "10.01 mm"}})] {
        for requirement in [json!({"lower": "0 mm", "upper": "0.03 mm", "target": "0.01 mm"}), json!({"lower": "-1 mm"}), json!(null)] {
            let p = request(&limits, &requirement);
            assert!(conforms(input, input, &p), "{p} doesn't match {input}");
            let r = session_at(ParamCheck::Warn).execute("tolerance.study.evaluate", &p).unwrap();
            assert!(conforms(output, output, &r), "{r} doesn't match {output}");
            assert!(r.get("param_warnings").is_none(), "{r}");
            session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
        }
    }
}

/// `inspect.tolerance_stack` ignores a field it does not know unless keys are checked strictly. Here
/// that would leave a limit unchecked, so it is refused in every mode, at every level.
#[test]
fn an_unknown_field_is_refused_in_every_mode() {
    let base = request(&json!("exact"), &json!({"lower": "0 mm"}));
    for level in ParamCheck::ALL {
        for pointer in ["", "/definition", "/definition/variables/0", "/definition/measures/0", "/definition/measures/0/requirement"] {
            let mut p = base.clone();
            p.pointer_mut(pointer).unwrap()["max_clearance"] = json!("1 mm");
            let e = session_at(level).execute("tolerance.study.evaluate", &p).unwrap_err().to_string();
            assert!(e.contains("max_clearance"), "{pointer}: {e}");
        }
    }
}

/// A chain's own fields, with a violated limit and one it cannot prove, keep to the schema as well.
#[test]
fn a_chain_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceStudyReply>();
    let schema = schema.as_value();
    let (mut variables, mut steps) = (vec![json!({"name": "Arm", "nominal": 10, "tolerance": 0.1})], Vec::new());
    for i in 0..24 {
        variables.push(json!({"name": format!("Turn {i}"), "nominal": 0, "tolerance": 60, "unit": "deg"}));
        steps.push(json!({"turn": {"about": "z", "by": {"variable": format!("Turn {i}")}}}));
        steps.push(json!({"move": {"x": {"variable": "Arm"}, "y": 0}}));
    }
    let mut request = json!({
        "variables": variables,
        "closing_dimensions": [
            {"name": "Reach", "equation": {"kind": "chain", "plane": "xy", "steps": steps, "read": "distance"}, "requirement": {"max": 100}},
            {"name": "x", "equation": {"kind": "chain", "steps": steps, "read": {"along": [1, 0, 0]}}, "requirement": {"min": -242.3}},
            {"name": "None", "equation": {"kind": "chain", "steps": [{"move": {"x": 0}}], "read": "distance"}}
        ]
    });
    let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &request).unwrap();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    let [reach, x, none] = r["closing_dimensions"].as_array().unwrap().as_slice() else { panic!("{r}") };
    assert!(reach["violations"][0].is_object() && x["undecided"][0].is_object() && x["found"].is_object(), "{r}");
    assert!(none.get("linear_estimate").is_none(), "{none}");
    request["closing_dimensions"][0]["equation"]["steps"][0]["turn"]["abuot"] = json!("z");
    assert!(session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &request).is_err());
}

/// A chain's own fields, with a violated limit, one it cannot prove and a distance of 0, keep to the
/// schemas as well.
#[test]
fn a_chain_keeps_to_the_schemas() {
    let (input, output) = (input_schema_for::<ToleranceStudyParams>(), output_schema_for::<ToleranceStudyReply>());
    let (input, output) = (input.as_value(), output.as_value());
    let limits = |by: &str| json!({"deviations": {"lower": format!("-{by}"), "upper": by}});
    let mut variables = vec![json!({"id": "arm", "nominal": {"expression": "10 mm"}, "limits": limits("0.1 mm")})];
    let mut steps = Vec::new();
    for i in 0..24 {
        variables.push(json!({"id": format!("t{i}"), "nominal": {"expression": "0 deg"}, "limits": limits("60 deg")}));
        steps.push(json!({"turn": {"about": "z", "by": {"variable": format!("t{i}")}}}));
        steps.push(json!({"move": {"x": {"variable": "arm", "factor": 1}, "y": "0 mm"}}));
    }
    let mut p = json!({"definition": {"variables": variables, "measures": [
        {"id": "reach", "equation": {"chain": {"plane": "xy", "steps": steps, "read": "distance"}}, "requirement": {"upper": "100 mm"}},
        {"id": "x", "equation": {"chain": {"steps": steps, "read": {"along": [1, 0, 0]}}}, "requirement": {"lower": "-242.3 mm"}},
        {"id": "none", "equation": {"chain": {"steps": [{"move": {"x": "0 mm"}}], "read": "distance"}}}
    ]}});
    assert!(conforms(input, input, &p), "{p} doesn't match {input}");
    let r = session_at(ParamCheck::Strict).execute("tolerance.study.evaluate", &p).unwrap();
    assert!(conforms(output, output, &r), "{r} doesn't match {output}");
    let [reach, x, none] = r["measures"].as_array().unwrap().as_slice() else { panic!("{r}") };
    assert_eq!((&reach["status"], &x["status"], &none["status"]), (&json!("violated"), &json!("undecided"), &json!("open")), "{r}");
    assert!(x["linear_estimate"].is_object() && none.get("linear_estimate").is_none(), "{r}");
    p["definition"]["measures"][0]["equation"]["chain"]["steps"][0]["turn"]["abuot"] = json!("z");
    for level in ParamCheck::ALL {
        assert!(session_at(level).execute("tolerance.study.evaluate", &p).is_err());
    }
}
