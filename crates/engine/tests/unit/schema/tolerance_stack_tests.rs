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
    assert_eq!(props["rss_sigma"]["exclusiveMinimum"], 0, "rss_sigma: {props}");
    assert_eq!(props["rss_sigma"]["maximum"], 12, "rss_sigma: {props}");
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let contributors = json!([{"nominal": 10.0, "tolerance": 0.1}]);
    let e = s.execute("inspect.tolerance_stack", &json!({"contributors": contributors, "rss_sigma": 0})).unwrap_err().to_string();
    assert!(e.contains("rss_sigma"), "{e}");
}

/// Today's behaviour, kept on purpose for this command (#36586): it has no upper limit to check, and a
/// `max_clearance` in the request changes nothing. The reply says so only when keys are checked, and
/// only strict checking refuses the request.
#[test]
fn today_an_unknown_max_clearance_is_ignored_unless_keys_are_checked_strictly() {
    const WHY: &str = "unknown key `max_clearance`; did you mean `min_clearance`?";
    let plain = json!({"contributors": [{"nominal": 10, "tolerance": 0.5}], "trials": 4});
    let mut limited = plain.clone();
    // Every trial is far above this limit.
    limited["max_clearance"] = json!(1);

    let mut s = crate::schema::tests::session_at(ParamCheck::Off);
    let want = run(&mut s, "inspect.tolerance_stack", plain);
    assert_eq!(run(&mut s, "inspect.tolerance_stack", limited.clone()), want);

    let mut warned = run(&mut crate::schema::tests::session_at(ParamCheck::Warn), "inspect.tolerance_stack", limited.clone());
    assert_eq!(warned.as_object_mut().unwrap().remove("param_warnings"), Some(json!([WHY])));
    assert_eq!(warned, want);

    let error = crate::schema::tests::session_at(ParamCheck::Strict).execute("inspect.tolerance_stack", &limited).unwrap_err().to_string();
    assert_eq!(error, format!("invalid parameters for `inspect.tolerance_stack`: {WHY}"));
}
