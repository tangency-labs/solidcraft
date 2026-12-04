use serde_json::Value;
use solidcraft_derive::json;

use super::{ControlNet, ControlNetParams, InspectNetParams, InspectNetReply};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<ControlNetParams>(), &["body", "face", "frame"]);
    assert_keys(input_schema_for::<InspectNetParams>(), &["add", "clear", "faces", "show"]);
}

/// The contracts refuse what the handlers refuse, with the handlers' messages.
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("model.control_net", json!({})),
        ("model.control_net", json!({"face": null})),
        ("model.control_net", json!({"face": "x"})),
        ("model.control_net", json!({"face": [1, 2]})),
        ("model.control_net", json!({"face": {"index": -1}})),
        ("model.control_net", json!({"face": {"index": 2.5}})),
        ("model.control_net", json!({"face": {"index": 0, "name": "x"}})),
        ("model.control_net", json!({"face": {"name": ""}})),
        ("model.control_net", json!({"face": {"name": 3}})),
        ("model.control_net", json!({"face": [0, 0, 0], "frame": "local"})),
        ("model.control_net", json!({"face": [0, 0, 0], "frame": 1})),
        ("model.control_net", json!({"face": [0, 0, 0], "body": 1})),
        ("model.control_net", json!({"face": [0, 0, 0], "body": ""})),
        ("inspect.control_net", json!({})),
        ("inspect.control_net", json!({"faces": []})),
        ("inspect.control_net", json!({"faces": null})),
        ("inspect.control_net", json!({"faces": 5})),
        ("inspect.control_net", json!({"faces": [[1, 2]]})),
        ("inspect.control_net", json!({"faces": [[0, 0, 0]], "show": "x"})),
        ("inspect.control_net", json!({"faces": [[0, 0, 0]], "show": {"knot_lines": true}})),
        ("inspect.control_net", json!({"faces": [[0, 0, 0]], "show": {"points": 1}})),
        ("inspect.control_net", json!({"faces": [[0, 0, 0]], "add": "yes"})),
        ("inspect.control_net", json!({"clear": "yes"})),
    ]);
}

/// Both commands reply as their output schemas say, with warnings in the warn mode for a
/// misspelt key and without them for good calls.
#[test]
fn control_net_commands_reply_with_their_schemas() {
    let (read, shown) = (output_schema_for::<ControlNet>(), output_schema_for::<InspectNetReply>());
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let matches = |schema: &schemars::Schema, r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let spline = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"distance": 20, "curves": [spline], "body_name": "Sheet"}));
    matches(&read, &run(&mut s, "model.control_net", json!({"face": [0, 0, 10]})), false);
    matches(&read, &run(&mut s, "model.control_net", json!({"face": {"index": 0}, "body": "Sheet", "frame": "component"})), false);
    matches(&read, &run(&mut s, "model.control_net", json!({"face": [0, 0, 10], "frme": "world"})), true);
    matches(&shown, &run(&mut s, "inspect.control_net", json!({"faces": [[0, 0, 10]], "show": {"points": false}})), false);
    matches(&shown, &run(&mut s, "inspect.control_net", json!({"faces": [[0, 0, 10]], "ad": true})), true);
    matches(&shown, &run(&mut s, "inspect.control_net", json!({"clear": true})), false);
}
