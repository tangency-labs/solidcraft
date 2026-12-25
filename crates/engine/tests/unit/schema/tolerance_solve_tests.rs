use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceSolveParams, ToleranceSolveReply};
use crate::schema::tests::{assert_keys, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn request(pin: f64, adjust: &Value, solve: &Value) -> Value {
    json!({
        "variables": [
            {"name": "Bore", "nominal": 10, "plus": 0.03, "minus": 0},
            {"name": "Pin", "nominal": 10, "tolerance": pin, "adjust": adjust}
        ],
        "closing_dimensions": [{
            "name": "Play",
            "equation": {"kind": "linear", "terms": [{"variable": "Bore"}, {"variable": "Pin", "coefficient": -1}]},
            "requirement": {"min": 0, "max": 0.04}
        }],
        "solve": solve
    })
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceSolveParams>(), &["closing_dimensions", "solve", "variables"]);
}

#[test]
fn tolerance_solve_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceSolveReply>();
    let schema = schema.as_value();
    let adjusts = [json!(null), json!({"choices": [9.98, 9.99]}), json!({"from": 9.9, "to": 10}), json!({"from": 9.9, "to": 10, "step": 0.01})];
    let questions = [
        json!({"find": "setting", "variable": "Pin"}),
        json!({"find": "travel", "variable": "Pin", "closing_dimension": "Play"}),
        json!({"find": "tolerance", "variable": "Bore"}),
    ];
    // Possible, possible only by adjusting, and not at all.
    for pin in [0.0, 0.01, 1.0] {
        for (adjust, solve) in adjusts.iter().flat_map(|a| questions.iter().map(move |q| (a, q))) {
            let r = session_at(ParamCheck::Strict).execute("tolerance.study.solve", &request(pin, adjust, solve)).unwrap();
            assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
            assert_eq!(r["answer"]["find"], solve["find"]);
        }
    }
    let mut misspelt = request(0.0, &adjusts[0], &questions[0]);
    misspelt["unit"] = json!("mm");
    let r = session_at(ParamCheck::Warn).execute("tolerance.study.solve", &misspelt).unwrap();
    assert!(r["param_warnings"][0].as_str().unwrap().contains("unit"), "{r}");
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(session_at(ParamCheck::Strict).execute("tolerance.study.solve", &misspelt).is_err());
}
