use solidcraft_derive::json;

use super::{PrintWeight, PrintWeightParams};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms, session_at};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<PrintWeightParams>(), &["bodies", "density", "infill", "line_width", "walls"]);
}

/// The handler reads the settings before the bodies, so each of these fails the same way.
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("inspect.print_weight", json!({"walls": -1})),
        ("inspect.print_weight", json!({"walls": 1.5})),
        ("inspect.print_weight", json!({"walls": "two"})),
        ("inspect.print_weight", json!({"line_width": 0})),
        ("inspect.print_weight", json!({"line_width": 1e12})),
        ("inspect.print_weight", json!({"infill": 101})),
        ("inspect.print_weight", json!({"infill": -1})),
        ("inspect.print_weight", json!({"density": 0})),
        ("inspect.print_weight", json!({"density": []})),
        ("inspect.print_weight", json!({"bodies": ["Nope"]})),
    ]);
}

#[test]
fn a_print_weight_replies_with_its_schema() {
    let schema = output_schema_for::<PrintWeight>();
    let schema = schema.as_value();
    let mut s: Session = session_at(ParamCheck::Warn);
    for (p, warned) in [(json!({}), false), (json!({"walls": null, "infill": 15.5}), false), (json!({"wals": 3}), true)] {
        if p.as_object().is_some_and(serde_json::Map::is_empty) {
            s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
        }
        let r = s.execute("inspect.print_weight", &p).unwrap();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    }
}
