use serde_json::json;

use super::{Undercuts, UndercutsParams};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<UndercutsParams>(), &["body", "max_steps", "pull"]);
}

/// The contract takes what the input schema allows: each call's check finds no issue exactly
/// when the call matches the schema. The handler refuses a pull without a length.
#[test]
fn the_check_takes_what_the_schema_allows() {
    let schema = input_schema_for::<UndercutsParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({}), true),
        (json!({"body": "Block"}), true),
        (json!({"pull": [0, 0, 1], "max_steps": 1}), true),
        (json!({"pull": {"x": 1, "y": 0, "z": 0}}), true),
        (json!({"body": 5}), false),
        (json!({"pull": [0, 0]}), false),
        (json!({"pull": "Z"}), false),
        (json!({"max_steps": 0}), false),
        (json!({"max_steps": 1.5}), false),
        (json!({"max_steps": "many"}), false),
        (json!({"colour": "red"}), false),
    ] {
        let issues = crate::schema::issues("inspect.undercuts", &p);
        assert_eq!(issues.is_empty(), takes, "{p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// `inspect.undercuts` replies with `Undercuts`: a part with an undercut, one that is clear, one
/// with a curved face and one the limit ends. In Warn, without warnings.
#[test]
fn undercuts_replies_match_its_output_schema() {
    let schema = output_schema_for::<Undercuts>();
    let schema = schema.as_value();
    let hole = ("solid.cylinder", json!({"base": [20, -5, 10], "axis": "Y", "radius": 3, "height": 40, "operation": "cut"}));
    let block = ("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    let ball = ("solid.sphere", json!({"radius": 8, "body_name": "Ball"}));
    for (parts, p, filled) in [
        (vec![block.clone(), hole], json!({}), "undercuts"),
        (vec![block.clone()], json!({"pull": [1, 1, 1], "body": "Block"}), ""),
        (vec![ball], json!({}), "unchecked"),
        (vec![block], json!({"max_steps": 1}), "unchecked"),
    ] {
        let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
        for (id, p) in parts {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let r = s.execute("inspect.undercuts", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        assert!(filled.is_empty() || r[filled].as_array().is_some_and(|a| !a.is_empty()), "{p}: {r}");
    }
}
