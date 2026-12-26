use serde_json::{Value, json};

use super::{TwinReadiness, TwinReadinessParams};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<TwinReadinessParams>(), &["component", "levels"]);
}

#[test]
fn replies_match_the_output_schema() {
    let schema = output_schema_for::<TwinReadiness>();
    let schema = schema.as_value();
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let empty = run(&mut s, "inspect.twin_readiness", json!({}));
    assert!(conforms(schema, schema, &empty), "{empty} doesn't match {schema}");
    assert_eq!(empty["ready"], true, "{empty}");
    assert_eq!(empty["schema_version"], 1, "{empty}");
    assert!(empty.get("param_warnings").is_none(), "{empty}");

    // A part nothing holds, with the Default material: issues of two categories, each with where.
    run(&mut s, "component.create", json!({"name": "Block", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let full = run(&mut s, "inspect.twin_readiness", json!({"unknown_extra": 1}));
    assert!(full.get("param_warnings").is_some(), "{full}");
    assert!(conforms(schema, schema, &full), "{full} doesn't match {schema}");
    let issues = full["issues"].as_array().cloned().unwrap_or_default();
    assert!(issues.len() >= 2, "{full}");
    for (i, issue) in issues.iter().enumerate() {
        assert_eq!(issue["priority"], i + 1, "{full}");
        assert!(issue["where"]["level"].is_u64() && issue["where"]["level_name"].is_string(), "{issue}");
    }
    let narrow = run(&mut s, "inspect.twin_readiness", json!({"levels": 1, "component": "root"}));
    assert!(conforms(schema, schema, &narrow), "{narrow} doesn't match {schema}");

    s.param_check = ParamCheck::Strict;
    assert!(s.execute("inspect.twin_readiness", &json!({"unknown_extra": 1})).is_err());
    assert!(s.execute("inspect.twin_readiness", &json!({"levels": "two"})).is_err());
}

#[test]
fn every_field_of_the_contract_and_the_reply_is_documented() {
    for schema in [output_schema_for::<TwinReadiness>(), input_schema_for::<TwinReadinessParams>()] {
        let root = schema.as_value();
        let mut nodes: Vec<(&str, &Value)> = vec![("(root)", root)];
        if let Some(defs) = root.get("$defs").and_then(Value::as_object) {
            nodes.extend(defs.iter().map(|(name, def)| (name.as_str(), def)));
        }
        for (name, node) in nodes {
            let Some(properties) = node.get("properties").and_then(Value::as_object) else { continue };
            for (field, property) in properties {
                assert!(property.get("description").is_some(), "{name}.{field} has no description: {property}");
            }
        }
    }
}

#[test]
fn the_issue_lists_are_closed() {
    let schema = output_schema_for::<TwinReadiness>();
    let find = |def: &str| crate::schema::tests::closed_list(&schema, def);
    assert_eq!(find("Category"), ["links", "mass", "motion"]);
    assert_eq!(find("Severity"), ["error", "hint", "warning"]);
    assert_eq!(
        find("IssueKind"),
        [
            "analysis_failed",
            "diverged_link",
            "doubtful_mass",
            "floating_group",
            "hidden_child_joints",
            "impossible_inertia",
            "link_unreadable",
            "missing_dynamics",
            "missing_limits",
            "missing_motion_link",
            "stale_link",
            "unconstrained_occurrence",
            "underconstrained_occurrence"
        ]
    );
    assert_eq!(find("CapKind"), ["child_files", "issues", "joints", "levels", "motion_link_hints", "occurrences"]);
}
