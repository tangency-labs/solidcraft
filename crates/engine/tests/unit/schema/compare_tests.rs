use serde_json::Value;
use solidcraft_derive::json;

use super::{CompareParams, Comparison};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<CompareParams>(), &["a", "b", "color", "max_points", "max_regions", "measure_regions", "spacing", "tolerance"]);
}

/// The handler reads the numbers and the colours before it looks for the bodies, so each of
/// these fails the same way on a design with none.
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("inspect.compare", json!({"tolerance": 0})),
        ("inspect.compare", json!({"tolerance": "x"})),
        ("inspect.compare", json!({"spacing": 2000})),
        ("inspect.compare", json!({"max_points": 1})),
        ("inspect.compare", json!({"max_regions": 0})),
        ("inspect.compare", json!({"color": 5})),
        ("inspect.compare", json!({"color": "red"})),
        ("inspect.compare", json!({"color": {"only_in_a": "#zz0000"}})),
        ("inspect.compare", json!({"color": {"only_in_b": [1, 2]}})),
        ("inspect.compare", json!({"a": 5})),
        ("inspect.compare", json!({"a": "A"})),
        ("inspect.compare", json!({})),
        ("inspect.compare", json!({"a": "X", "b": "Y"})),
    ]);
}

/// #10994: a comparison replies as its output schema says, in Warn without warnings for good
/// calls and with them for a misspelt key: a box and its copy (identical, no regions), and the
/// copy with a boss, compared with every key and coloured both ways.
#[test]
fn a_comparison_replies_with_its_schema() {
    let schema = output_schema_for::<Comparison>();
    let matches = |r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, 0, 0], "copy": true}));
    let base_identical = s.scratch();
    run(&mut s, "solid.box", json!({"length": 6, "width": 5, "height": 2, "corner": [5, 5, 10], "operation": "join", "targets": ["A (2)"]}));
    crate::run_parallel(4, |i| match i {
        0 => {
            let mut s0 = base_identical.scratch();
            s0.param_check = ParamCheck::Warn;
            let r = run(&mut s0, "inspect.compare", json!({}));
            matches(&r, false);
            assert!(r["identical"] == true && r["regions"] == json!([]) && r.get("colored_faces").is_none(), "{r}");
        }
        1 => {
            let mut s1 = s.scratch();
            s1.param_check = ParamCheck::Warn;
            let r = run(
                &mut s1,
                "inspect.compare",
                json!({"a": "A", "b": "A (2)", "tolerance": 0.01, "spacing": 0.5, "max_points": 1e6, "max_regions": 10, "color": true}),
            );
            matches(&r, false);
            assert_eq!((r["regions"][0]["side"].as_str(), r["identical"].as_bool()), (Some("only_in_b"), Some(false)), "{r}");
            assert!(r["colored_faces"].as_u64().is_some_and(|n| n > 0), "{r}");
        }
        2 => {
            let mut s2 = s.scratch();
            s2.param_check = ParamCheck::Warn;
            let r = run(&mut s2, "inspect.compare", json!({"a": "A", "b": "A (2)", "color": {"only_in_b": "#123456", "only_in_a": null}}));
            matches(&r, false);
        }
        _ => {
            let mut s3 = s.scratch();
            s3.param_check = ParamCheck::Warn;
            matches(&run(&mut s3, "inspect.compare", json!({"a": "A", "b": "A (2)", "color": false, "tolerence": 1})), true);
        }
    });
}

/// A `color` string in the published schema carries the same pattern the handler checks.
#[test]
fn the_color_string_has_a_pattern() {
    let schema = serde_json::to_string(&input_schema_for::<CompareParams>()).unwrap();
    assert!(schema.contains(r"^\\s*#?[0-9a-fA-F]{6}\\s*$"), "{schema}");
}

/// `measure_regions` (#24537): anything but a boolean or null is refused the same way by the
/// handler and in strict mode, before the bodies are looked for; true, false and null are good
/// calls, and a reply without the cuts still matches the output schema.
#[test]
fn measure_regions_is_a_boolean() {
    assert_strict_keeps_todays_errors(&[
        ("inspect.compare", json!({"measure_regions": "no"})),
        ("inspect.compare", json!({"measure_regions": 0})),
        ("inspect.compare", json!({"measure_regions": [false]})),
    ]);
    let schema = output_schema_for::<Comparison>();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "B"}));
    let flags = [json!(true), json!(false), Value::Null];
    crate::run_parallel(flags.len(), |i| {
        let flag = &flags[i];
        let mut s_run = s.scratch();
        s_run.param_check = ParamCheck::Warn;
        let r = run(&mut s_run, "inspect.compare", json!({"a": "A", "b": "B", "measure_regions": flag.clone()}));
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        let measured = r["regions"][0]["measured_by"].as_str();
        assert_eq!(measured, Some(if *flag == false { "not measured" } else { "boolean" }), "{flag}: {r}");
    });
}

/// `MeasuredBy::Sampled` serializes as `"sampled"` and matches the output schema.
#[test]
fn sampled_measured_by_matches_the_output_schema() {
    let schema = output_schema_for::<super::MeasuredBy>();
    let schema = schema.as_value();
    let sampled = serde_json::to_value(super::MeasuredBy::Sampled).unwrap_or_default();
    assert_eq!(sampled, json!("sampled"));
    assert!(conforms(schema, schema, &sampled), "{sampled} doesn't match {schema}");
}
