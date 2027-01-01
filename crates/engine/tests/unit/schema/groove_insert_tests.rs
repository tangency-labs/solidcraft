use serde_json::json;

use super::{GrooveInsert, GrooveInsertParams};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<GrooveInsertParams>(), &["axis", "body", "groove", "holder", "insert_width", "offset"]);
}

/// The contract takes what the input schema allows: each call's check finds no issue exactly
/// when the call matches the schema.
#[test]
fn the_check_takes_what_the_schema_allows() {
    let schema = input_schema_for::<GrooveInsertParams>();
    let schema = schema.as_value();
    let holder = |width: f64, setback: f64| json!({"groove": [1, 2, 3], "insert_width": 2, "holder": {"shank_width": width, "setback": setback}});
    for (p, takes) in [
        (json!({"groove": [1, 2, 3], "insert_width": 2}), true),
        (json!({"groove": {"x": 1, "y": 2, "z": 3}, "insert_width": 0.5, "offset": -1.5, "body": "Shaft"}), true),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "axis": null, "offset": null, "holder": null, "body": null}), true),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "axis": "Z"}), true),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "axis": {"edge": [1, 2, 3]}}), true),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}}), true),
        (json!({"groove": [1, 2, 3], "insert_width": 10000, "offset": -10000}), true),
        (holder(5.0, 0.6), true),
        (holder(5.0, 0.0), true),
        (holder(0.0, 0.6), false),
        (holder(5.0, -0.1), false),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "holder": {"shank_width": 5}}), false),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "holder": {"shank_width": 5, "setback": 1, "hand": "left"}}), false),
        (json!({}), false),
        (json!({"groove": [1, 2, 3]}), false),
        (json!({"insert_width": 2}), false),
        (json!({"groove": [1, 2], "insert_width": 2}), false),
        (json!({"groove": [1, 2, 3], "insert_width": 0}), false),
        (json!({"groove": [1, 2, 3], "insert_width": "2 mm"}), false),
        (json!({"groove": [1, 2, 3], "insert_width": 10001}), false),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "offset": 10001}), false),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "axis": 5}), false),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "body": 5}), false),
        (json!({"groove": [1, 2, 3], "insert_width": 2, "width": 2}), false),
    ] {
        let issues = crate::schema::issues("inspect.groove_insert", &p);
        assert_eq!(issues.is_empty(), takes, "{p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// `inspect.groove_insert` replies with `GrooveInsert`, its contract taking each call: an insert
/// that fits, one that cuts the shoulders, one blocked over the floor, and each state of the
/// holder. In Warn, without warnings.
#[test]
fn groove_insert_replies_match_its_output_schema() {
    let schema = output_schema_for::<GrooveInsert>();
    let schema = schema.as_value();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("solid.cylinder", json!({"height": 30, "radius": 19, "body_name": "Shaft"}));
    for (z, height) in [(0, 12), (15, 15)] {
        run("solid.cylinder", json!({"base": [0, 0, z], "height": height, "radius": 20, "operation": "join", "targets": ["Shaft"]}));
    }
    run("solid.box", json!({"length": 4, "width": 2, "height": 0.5, "corner": [15.5, -1, 12], "operation": "join", "targets": ["Shaft"]}));
    for (more, insert, holder) in [
        (json!({"insert_width": 2}), "clear", "unchecked"),
        (json!({"insert_width": 3}), "blocked", "unchecked"),
        (json!({"insert_width": 4, "axis": "Z", "holder": {"shank_width": 5, "setback": 0.6}}), "blocked", "blocked"),
        (json!({"insert_width": 2, "offset": 0.25, "body": "Shaft", "holder": {"shank_width": 2, "setback": 0.6}}), "clear", "clear"),
    ] {
        let mut p = more.clone();
        p["groove"] = json!([0, 19, 13.5]);
        let r = run("inspect.groove_insert", p);
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{more}: {r}");
        assert_eq!((r["insert"]["clearance"].as_str(), r["holder"]["clearance"].as_str()), (Some(insert), Some(holder)), "{more}: {r}");
    }
}
