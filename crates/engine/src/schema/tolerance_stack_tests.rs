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
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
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

    let mut strict = Session { param_check: ParamCheck::Strict, ..Session::default() };
    assert!(strict.execute("inspect.tolerance_stack", &json!({"contributors": [{"nominal": 10.0}], "bad_key": 1})).is_err());
    assert!(strict.execute("inspect.tolerance_stack", &json!({"contributors": [{"nominal": 10.0, "tolerance": 0.05}], "trials": 100})).is_ok());
}
