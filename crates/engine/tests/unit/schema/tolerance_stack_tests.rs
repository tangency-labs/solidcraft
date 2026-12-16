use serde_json::Value;
use solidcraft_derive::json;

use super::{ToleranceStackParams, ToleranceStackReply};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ToleranceStackParams>(), &["contributors", "min_clearance", "rss_sigma", "seed", "trials"]);
}

#[test]
fn tolerance_stack_replies_with_its_schema() {
    let schema = output_schema_for::<ToleranceStackReply>();
    let schema = schema.as_value();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let r = run(
        &mut s,
        "inspect.tolerance_stack",
        json!({
            "contributors": [
                {"name": "Bore", "nominal": 10.05, "plus": 0.025, "minus": 0.0, "sign": 1.0, "coating_thickness": 0.01, "coating_surfaces": 2},
                {"name": "Pin", "nominal": 10.0, "tolerance": 0.015, "sign": -1.0}
            ],
            "trials": 500,
            "seed": 7
        }),
    );
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");

    let mut strict = crate::schema::tests::session_at(ParamCheck::Strict);
    assert!(strict.execute("inspect.tolerance_stack", &json!({"contributors": [{"nominal": 10.0}], "bad_key": 1})).is_err());
    assert!(strict.execute("inspect.tolerance_stack", &json!({"contributors": [{"nominal": 10.0, "tolerance": 0.05}], "trials": 100})).is_ok());
}

#[test]
fn the_sigma_fields_start_above_zero_as_the_command_does() {
    let schema = input_schema_for::<ToleranceStackParams>();
    let props = &schema.as_value()["properties"];
    for key in ["rss_sigma"] {
        assert_eq!(props[key]["exclusiveMinimum"], 0, "{key}: {props}");
        assert_eq!(props[key]["maximum"], 12, "{key}: {props}");
    }
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let contributors = json!([{"nominal": 10.0, "tolerance": 0.1}]);
    let e = s.execute("inspect.tolerance_stack", &json!({"contributors": contributors, "rss_sigma": 0})).unwrap_err().to_string();
    assert!(e.contains("rss_sigma"), "{e}");
}
