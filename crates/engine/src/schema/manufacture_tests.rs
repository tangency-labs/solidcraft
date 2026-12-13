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
    assert_keys(input_schema_for::<super::OpCopyParams>(), &["name", "op", "setup"]);
}

#[test]
fn an_operation_copy_replies_with_its_schema() {
    let schema = output_schema_for::<super::OpCopyResult>();
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    pocket(&mut s);
    let r = run(&mut s, "cam.op.copy", json!({"op": "Pocket1"}));
    assert!(conforms(schema.as_value(), schema.as_value(), &r), "{r} doesn't match {schema:?}");
    assert_eq!(r["name"], "Pocket1 copy");
    assert!(r["operation"].as_u64().is_some() && r["cut_length"].as_f64().is_some(), "{r}");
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

#[test]
fn the_engagement_driven_command_publishes_its_contract_and_matches_its_reply() {
    assert_keys(
        input_schema_for::<super::CamEngagementDrivenParams>(),
        &[
            "bottom",
            "clearance",
            "climb",
            "coolant",
            "faces",
            "feed",
            "floor_allowance",
            "library",
            "max_arc",
            "max_feed",
            "max_steps",
            "min_cut",
            "name",
            "plunge_feed",
            "profiles",
            "ramp_angle",
            "retract",
            "setup",
            "sketch",
            "spindle_rpm",
            "stepdown",
            "tolerance",
            "tool",
            "top",
            "wall_allowance",
        ],
    );
    // A key the command does not take is reported against the contract, without running it.
    let issues = crate::schema::issues("cam.op.engagement_driven", &json!({"sketch": "Pocket", "tool": 1, "max_ark": "90 deg"}));
    assert!(issues.iter().any(|i| i.message.contains("max_ark")), "{issues:?}");

    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [24, 18]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "cam.tool.define", json!({"number": 1, "kind": "flat", "diameter": 6}));
    run(&mut s, "cam.setup.create", json!({}));
    let r = run(
        &mut s,
        "cam.op.engagement_driven",
        json!({"sketch": "Pocket", "tool": 1, "spindle_rpm": 12000, "feed": 600, "bottom": -2, "stepdown": 2}),
    );
    let schema = output_schema_for::<super::CamEngagementDrivenResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &r), "{r} doesn't match {schema:?}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    assert_eq!(r["name"], "Engagement1");
    // Creating works out no path: its path stats and rest are the reads'.
    assert!(r.get("cut_length").is_none() && r.get("rest_area").is_none() && r.get("warnings").is_none(), "{r}");
    let listed = run(&mut s, "cam.list", json!({}));
    let op = &listed["setups"][0]["operations"][0];
    assert!(op["toolpath"]["cut_length"].as_f64().is_some_and(|v| v > 0.0), "{listed}");
    // The rest is its own field; the warnings are lines for every kind, never a count.
    assert!(op["rest_area"].as_f64().is_some_and(|v| v > 0.0), "{listed}");
    let warnings = op["warnings"].as_array().unwrap_or_else(|| panic!("no warnings in {listed}"));
    assert!(!warnings.is_empty() && warnings.iter().all(|w| w.as_str().is_some_and(|w| w.contains("at Z "))), "{listed}");
}
