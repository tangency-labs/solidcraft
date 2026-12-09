use serde_json::{Value, json};

use super::{CamEngagementParams, CamEngagementResult};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A 40 × 30 pocket sketched on XY with a 6 mm end mill and a setup to cut it.
fn pocket(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(s, "sketch.finish", json!({}));
    run(s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(s, "cam.setup.create", json!({}));
    run(
        s,
        "cam.op.pocket",
        json!({"sketch": "Pocket", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -5, "stepdown": 2.5, "stepover": 2.5}),
    );
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<CamEngagementParams>(), &["limit", "moves", "op", "samples", "setup", "step"]);
}

/// The reply matches its schema, in Warn, with no warnings for a good call and with them for a
/// misspelt key (which then changes nothing in the request).
#[test]
fn an_engagement_check_replies_with_its_schema() {
    let schema = output_schema_for::<CamEngagementResult>();
    let matches = |r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    pocket(&mut s);
    let r = run(&mut s, "cam.engagement", json!({}));
    matches(&r, false);
    assert_eq!(r["checked"], "engagement-checked");
    assert_eq!(r["limit_deg"], 90.0);
    assert_eq!(r["operations"][0]["kind"], "pocket");
    assert!(r["operations"][0]["moves"].as_array().is_some_and(|m| !m.is_empty()), "{r}");
    // Every key, one operation alone, no move list, and an angle written as an expression.
    let r = run(&mut s, "cam.engagement", json!({"op": "Pocket1", "limit": "60 deg", "step": "1.5 mm", "samples": 4000, "moves": false}));
    matches(&r, false);
    assert!(r["operations"][0]["moves"].as_array().is_some_and(Vec::is_empty), "{r}");
    assert!(r["operations"][0]["samples"].as_u64().is_some_and(|n| n <= 4000), "{r}");
    matches(&run(&mut s, "cam.engagement", json!({"setap": "x"})), true);
}
