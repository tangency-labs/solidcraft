//! Tests of the shared types and the checking machinery, and helpers for the per-module tests
//! (`features_tests.rs`, …).

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use serde_json::Value;
use solidcraft_derive::json;

use super::check::schema_keys;
use super::features::{BoxParams, ExtrudeParams};
use super::types::{RevolveAxis, RevolveConventionParam, RevolveDirection, RevolveToPoint};
use super::*;
use crate::Session;

// The helpers other modules' tests use: one file, also built by tests/unit/schema/.
#[path = "test_helpers.rs"]
mod helpers;
pub(crate) use helpers::*;

/// A new session, for the shared helpers (test_helpers.rs): the lib tests run without the family
/// crates, so a plain one.
fn new_session() -> Session {
    Session::default()
}

fn parse<T: DeserializeOwned>(v: Value) -> Option<T> {
    serde_json::from_value(v).ok()
}

fn box_contract() -> TypedContract<BoxParams> {
    TypedContract::new()
}

fn messages(issues: &[Issue]) -> Vec<String> {
    issues.iter().map(|i| i.message.clone()).collect()
}

#[test]
fn immutable_read_queries_keep_strict_refusal_and_warning_contracts_without_a_session() {
    use std::cell::Cell;

    let params = json!({"tolerance":0.01,"tolernace":0.02});
    let calls = Cell::new(0);
    let query = || {
        calls.set(calls.get() + 1);
        Ok(json!({"read_only":true}))
    };
    assert!(run_read_query_checked(ParamCheck::Strict, &params, "form.prototype.validate", query).is_err());
    assert_eq!(calls.get(), 0, "strict contract refusal must precede query execution");
    let warned = run_read_query_checked(ParamCheck::Warn, &params, "form.prototype.validate", query).unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(warned["read_only"], true);
    let mut legacy = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let legacy = super::check::run_checked_as(&mut legacy, &params, "form.prototype.validate", |_, _| Ok(json!({"read_only":true}))).unwrap();
    assert_eq!(warned, legacy, "an immutable query must retain the complete existing command warning payload");
    // Validate denies unknown fields: one typo produces both the shared key
    // warning and a typed-deserialization issue. Neither may be dropped.
    assert!(serde_json::from_value::<super::forms_prototype::Validate>(params.clone()).is_err());
    let warnings = warned["param_warnings"].as_array().unwrap();
    assert!(warnings.contains(&json!("unknown key `tolernace`; did you mean `tolerance`?")));
    assert!(warnings.iter().any(|warning| warning.as_str().is_some_and(|message| message.contains("unknown field `tolernace`"))));
    let off = run_read_query_checked(ParamCheck::Off, &params, "form.prototype.validate", query).unwrap();
    assert_eq!(calls.get(), 2);
    assert!(off.get("param_warnings").is_none());
    let failed =
        run_read_query_checked(ParamCheck::Warn, &params, "form.prototype.validate", || Err(crate::EngineError::Other("query refused".into())));
    assert_eq!(failed.unwrap_err().to_string(), "query refused");
}

#[test]
fn plugin_remove_defaults_to_keeping_user_data_in_the_schema_and_parser() {
    let schema = input_schema_for::<plugin::RemoveParams>();
    let root = schema.as_value();
    assert_eq!(root["required"], json!(["id"]));
    assert_eq!(root["properties"]["remove_user_data"]["default"], false);
    for (params, expected) in [
        (json!({"id":"gears"}), false),
        (json!({"id":"gears", "remove_user_data":false}), false),
        (json!({"id":"gears", "remove_user_data":true}), true),
    ] {
        assert!(conforms(root, root, &params));
        assert_eq!(parse::<plugin::RemoveParams>(params).unwrap().remove_user_data, expected);
    }
    for value in [json!(null), json!("false"), json!(0)] {
        let params = json!({"id":"gears", "remove_user_data":value});
        assert!(!conforms(root, root, &params));
        assert!(parse::<plugin::RemoveParams>(params).is_none());
    }
}

#[test]
fn expressions_accept_what_params_expr_accepts() {
    for v in [json!(5), json!(-2.5), json!("w / 2"), json!("  30 mm  "), json!(999_999_999.0)] {
        let want = crate::params::expr(&json!({ "v": v.clone() }), "v");
        assert_eq!(parse::<LengthExpr>(v.clone()).map(|e| e.0), want, "{v}");
        assert_eq!(parse::<NumberExpr>(v.clone()).map(|e| e.0), want, "{v}");
        assert!(want.is_some(), "{v}");
    }
    let long = "x".repeat(4097);
    // The cap is in bytes: 2049 two-byte characters are too long (the schema's maxLength counts
    // characters, so it can't say this).
    let wide = "é".repeat(2049);
    for v in [json!(true), json!(null), json!(""), json!("   "), json!(1e9), json!(-1e9), json!([1]), json!({}), json!(long), json!(wide)] {
        assert!(crate::params::expr(&json!({ "v": v.clone() }), "v").is_none(), "{v}");
        assert!(parse::<LengthExpr>(v.clone()).is_none(), "{v}");
        assert!(parse::<AngleExpr>(v.clone()).is_none(), "{v}");
        assert!(parse::<NumberExpr>(v.clone()).is_none(), "{v}");
    }
}

/// `AxisDir` accepts what `features::axis_dir_form` reads (X, Y or Z trimmed of what Rust's
/// `trim` removes, in any case, or a non-zero vector), and its schema agrees: its string pattern
/// allows exactly that whitespace (`conforms` doesn't read patterns), and a schema can't refuse
/// the zero vector. `ScaleFactors` takes exactly three numbers or expressions.
#[test]
fn axes_and_scale_factors_match_their_readers() {
    let root = schemars::schema_for!(AxisDir);
    let root = root.as_value();
    for v in [json!("X"), json!(" y "), json!("z"), json!("\u{85}Z\u{3000}"), json!([0, 0, 1]), json!([1, 2, 3]), json!({"x": 0, "y": 1, "z": 0})] {
        assert!(crate::cmd::axis_dir_form(&v).is_ok(), "{v}");
        assert!(parse::<AxisDir>(v.clone()).is_some(), "{v}");
        assert!(conforms(root, root, &v), "{v}");
    }
    for v in [json!("W"), json!("XY"), json!(""), json!("x\u{feff}"), json!([1, 2]), json!(null), json!(true), json!([0, 0, 0])] {
        assert!(crate::cmd::axis_dir_form(&v).is_err(), "{v}");
        assert!(parse::<AxisDir>(v.clone()).is_none(), "{v}");
        if !v.is_string() {
            assert_eq!(conforms(root, root, &v), v == json!([0, 0, 0]), "{v}");
        }
    }
    // The same class as the expression schema's, whose text `the_blank_pattern_matches_trim` pins.
    let ws = super::types::not_blank_pattern().trim_start_matches("[^").trim_end_matches(']').to_string();
    let pattern = root.pointer("/anyOf/0/pattern").and_then(Value::as_str);
    assert_eq!(pattern, Some(format!("^[{ws}]*[XYZxyz][{ws}]*$").as_str()));
    let root = schemars::schema_for!(ScaleFactors);
    let root = root.as_value();
    for v in [json!([1, 2, 3]), json!([1, "k / 2", 2.5])] {
        assert!(parse::<ScaleFactors>(v.clone()).is_some(), "{v}");
        assert!(conforms(root, root, &v), "{v}");
    }
    for v in [json!([1, 2]), json!([1, 2, 3, 4]), json!([1, true, 2]), json!([1, "", 2]), json!("2"), json!({})] {
        assert!(parse::<ScaleFactors>(v.clone()).is_none(), "{v}");
        assert!(!conforms(root, root, &v), "{v}");
    }
}

/// A cylinder's `AxisDirExpr` (#18822) takes what `AxisDir` takes, and `[x, y, z]` or
/// `{x, y, z}` with expressions among the numbers; its schema agrees with its reader, except
/// for the zero vector, which a schema can't refuse.
#[test]
fn an_expression_axis_matches_its_reader() {
    let root = schemars::schema_for!(AxisDirExpr);
    let root = root.as_value();
    let given = [json!("X"), json!(" y "), json!([0, 0, 1]), json!([0, "-sin(t)", "-cos(t)"]), json!({"x": "a", "y": 0, "z": 1})];
    for v in given {
        assert!(crate::cmd::axis_expr_form(&v).is_ok(), "{v}");
        assert!(parse::<AxisDirExpr>(v.clone()).is_some(), "{v}");
        assert!(conforms(root, root, &v), "{v}");
    }
    for v in [json!("W"), json!([1, 2]), json!([0, "", 1]), json!([0, true, "a"]), json!({"x": "a"}), json!(null), json!([0, 0, 0])] {
        assert!(crate::cmd::axis_expr_form(&v).is_err(), "{v}");
        assert!(parse::<AxisDirExpr>(v.clone()).is_none(), "{v}");
        if !v.is_string() {
            assert_eq!(conforms(root, root, &v), v == json!([0, 0, 0]), "{v}");
        }
    }
    // Plain numbers are normalized, as `AxisDir` reads them; expressions are kept as given.
    let d = crate::cmd::axis_expr_form(&json!([0, 0, 2])).unwrap();
    assert_eq!(d.map(|e| e.to_string()), ["0", "0", "1"]);
    let d = crate::cmd::axis_expr_form(&json!([0, "-sin(t)", 2])).unwrap();
    assert_eq!(d.map(|e| e.to_string()), ["0", "-sin(t)", "2"]);
}

#[test]
fn points_accept_what_the_point_readers_accept() {
    assert!(parse::<Point3>(json!([1, 2, 3])).is_some());
    assert!(parse::<Point3>(json!({"x": 1, "y": 2, "z": 3, "label": "extra keys are fine"})).is_some());
    for v in [json!([1, 2]), json!([1, 2, 3, 4]), json!(["a", 2, 3]), json!(null), json!({"x": 1, "y": 2}), json!([1e9, 0, 0])] {
        assert!(parse::<Point3>(v.clone()).is_none(), "{v}");
    }
    assert!(parse::<Point2>(json!([1, 2])).is_some());
    assert!(parse::<Point2>(json!([1, 2, 3])).is_none());
    assert!(parse::<PointExpr3>(json!([1, "w / 2", 3])).is_some());
    assert!(parse::<PointExpr3>(json!({"x": "a", "y": 0, "z": "b + 1"})).is_some());
    for v in [json!([1, 2]), json!(null), json!([true, 1, 2]), json!({"x": 1, "y": 2}), json!("origin")] {
        assert!(parse::<PointExpr3>(v.clone()).is_none(), "{v}");
    }
}

/// A direction and a move read numbers exactly as a point does (#23215): only their meaning, and
/// so their published description, differs. Unit text is refused by all of them, as before.
#[test]
fn directions_and_moves_accept_what_points_accept() {
    let three =
        [json!([1, 2, 3]), json!([0, 0, 0]), json!({"x": 1, "y": 2, "z": 3}), json!([1, 2]), json!([1e9, 0, 0]), json!(["2 in", 0, 0]), json!(null)];
    for v in three {
        let point = parse::<Point3>(v.clone()).map(|p| p.0);
        assert_eq!(parse::<Direction3>(v.clone()).map(|d| d.0), point, "{v}");
        assert_eq!(parse::<Move3>(v.clone()).map(|m| m.0), point, "{v}");
    }
    let two = [json!([1, 2]), json!([0, 0]), json!({"x": 1, "y": 2}), json!([1, 2, 3]), json!(["2 in", 0]), json!(null)];
    for v in two {
        let point = parse::<Point2>(v.clone()).map(|p| p.0);
        assert_eq!(parse::<Direction2>(v.clone()).map(|d| d.0), point, "{v}");
        assert_eq!(parse::<Move2>(v.clone()).map(|m| m.0), point, "{v}");
    }
}

/// No command publishes a direction as a point in mm (#23215): a property named like a
/// direction refers to a direction type, never to `Point3` or `Point2`, directly or as one of
/// its alternatives. Nested objects count too (an explicit plane's `normal`, `x_dir` and `y_dir`),
/// so the walk follows properties, items, alternatives and `$ref`s into `$defs`.
#[test]
fn no_command_publishes_a_direction_as_a_point() {
    const DIRECTION_KEYS: [&str; 13] =
        ["along", "axis", "dir", "dir1", "dir2", "direction", "direction2", "hook", "normal", "pull", "rotate_axis", "x_dir", "y_dir"];
    let refs = |property: &Value| -> Vec<String> {
        let mut found: Vec<String> = property.get("$ref").and_then(Value::as_str).map(str::to_string).into_iter().collect();
        for key in ["anyOf", "oneOf"] {
            for item in property.get(key).and_then(Value::as_array).into_iter().flatten() {
                found.extend(item.get("$ref").and_then(Value::as_str).map(str::to_string));
            }
        }
        found
    };
    fn walk(node: &Value, root: &Value, path: &str, seen: &mut BTreeSet<String>, visit: &mut dyn FnMut(&str, &str, &Value)) {
        if let Some(r) = node.get("$ref").and_then(Value::as_str) {
            let name = r.rsplit('/').next().unwrap_or(r);
            if seen.insert(name.to_string())
                && let Some(def) = root.get("$defs").and_then(|d| d.get(name))
            {
                walk(def, root, &format!("{path}<{name}>"), seen, visit);
            }
        }
        for (key, property) in node.get("properties").and_then(Value::as_object).into_iter().flatten() {
            visit(path, key, property);
            walk(property, root, &format!("{path}.{key}"), seen, visit);
        }
        for key in ["anyOf", "oneOf", "allOf", "prefixItems"] {
            for item in node.get(key).and_then(Value::as_array).into_iter().flatten() {
                walk(item, root, path, seen, visit);
            }
        }
        for key in ["items", "additionalProperties"] {
            if let Some(item) = node.get(key).filter(|v| v.is_object()) {
                walk(item, root, &format!("{path}[]"), seen, visit);
            }
        }
    }
    let mut checked = 0;
    let mut nested = 0;
    let mut wrong = Vec::new();
    for spec in crate::cmd::command_specs() {
        let Some(c) = spec.contract else { continue };
        let schema = c.input_schema();
        let root = schema.as_value();
        let mut seen = BTreeSet::new();
        walk(root, root, "", &mut seen, &mut |path, key, property| {
            if !DIRECTION_KEYS.contains(&key) {
                return;
            }
            checked += 1;
            if !path.is_empty() {
                nested += 1;
            }
            if refs(property).iter().any(|r| r.ends_with("/Point3") || r.ends_with("/Point2")) {
                wrong.push(format!("{} `{path}.{key}`", spec.id));
            }
        });
    }
    assert!(wrong.is_empty(), "published as a point in mm: {}", wrong.join(", "));
    assert!(checked >= 20, "only {checked} direction properties were checked");
    assert!(nested >= 3, "only {nested} nested direction properties were checked");
}

#[test]
fn names_and_lists() {
    assert_eq!(parse::<StringList>(json!("A")).map(|l| l.0), Some(vec!["A".to_string()]));
    assert_eq!(parse::<StringList>(json!(["A", "B"])).map(|l| l.0), Some(vec!["A".to_string(), "B".to_string()]));
    let too_many: Vec<&str> = vec!["x"; 10_001];
    for v in [json!([1]), json!(5), json!(null), json!(too_many.clone())] {
        assert!(parse::<StringList>(v.clone()).is_none(), "{v}");
    }
    let c = TypedContract::<ExtrudeParams>::new();
    assert_eq!(messages(&c.check(&json!({"distance": 5, "targets": too_many}))), vec!["`targets` must have at most 10000 items"]);
    assert!(parse::<IdOrName>(json!(3)).is_some());
    assert!(parse::<IdOrName>(json!("Base")).is_some());
    assert!(parse::<IdOrName>(json!(null)).is_none());
}

#[test]
fn operations_match_operation_parse() {
    for s in [
        "new",
        "join",
        "cut",
        "intersect",
        "newbody",
        "newcomponent",
        "union",
        "add",
        "subtract",
        "difference",
        "intersection",
        "New Body",
        "NEW-body",
        "Cut",
    ] {
        assert!(parse::<OperationParam>(json!(s)).is_some(), "{s}");
        assert!(parse::<ExtrudeOperation>(json!(s)).is_some(), "{s}");
    }
    assert!(parse::<OperationParam>(json!("auto")).is_none(), "box takes no auto");
    assert!(parse::<ExtrudeOperation>(json!("AUTO")).is_some());
    assert!(parse::<ExtrudeOperation>(json!(" auto")).is_none(), "auto is matched without trimming");
    for v in [json!("bogus"), json!(5), json!(null)] {
        assert!(parse::<OperationParam>(v.clone()).is_none(), "{v}");
    }
}

#[test]
fn extrude_keywords() {
    assert!(parse::<DirectionParam>(json!("SYMMETRIC")).is_some());
    assert!(parse::<DirectionParam>(json!("flip")).is_some());
    assert!(parse::<DirectionParam>(json!(" symmetric")).is_none(), "not trimmed");
    assert!(parse::<ExtentKeyword>(json!("Through_All")).is_some());
    assert_eq!(parse::<ExtentKeyword>(json!("To_Next")), Some(ExtentKeyword::ToNext));
    assert!(parse::<ExtentKeyword>(json!("to_object")).is_none());
    assert!(parse::<ConventionParam>(json!("total_distance")).is_some());
    assert!(parse::<ConventionParam>(json!("Total_Distance")).is_none(), "serde, case-sensitive");
    assert!(parse::<ThinSideParam>(json!(" Two-Sides ")).is_some(), "ThinSide::parse trims and maps '-'");
    assert!(parse::<ThinSideParam>(json!("middle")).is_none());
}

#[test]
fn profiles_match_features_profiles() {
    for v in [
        json!("all"),
        json!("ALL"),
        json!(0),
        json!([0, 1]),
        json!([{"point": [1, 2]}]),
        json!([["l1", "l2"]]),
        json!([{"curves": ["l1"]}]),
        // A list that mixes forms is read with the feature's sketch.
        json!([0, {"point": [1, 2]}]),
        json!([{"curves": ["l1"]}, {"point": [1, 2]}]),
    ] {
        assert!(parse::<ProfilesParam>(v.clone()).is_some(), "{v}");
    }
    for v in
        [json!("none"), json!([]), json!([true]), json!(null), json!(-1), json!([0, {"point": "x"}]), json!([0, {"point": [1, 2], "curves": []}])]
    {
        assert!(parse::<ProfilesParam>(v.clone()).is_none(), "{v}");
    }
    let c = TypedContract::<ExtrudeParams>::new();
    let issue = |profiles: Value| messages(&c.check(&json!({"distance": 5, "profiles": profiles})));
    assert_eq!(issue(json!([])), vec!["`profiles` is empty"]);
    assert_eq!(issue(json!(1.5)), vec!["`profiles` must be \"all\", an index or a list"]);
    assert_eq!(issue(json!(vec![0; 10_001])), vec!["`profiles` must have at most 10000 items"]);
}

#[test]
fn unsupported_profile_objects_offer_valid_public_examples() {
    let contract = TypedContract::<ExtrudeParams>::new();
    for profiles in [
        json!({"type": "curves", "loops": [["c1"], ["c2"]]}),
        json!({"type": "curves", "loops": [["c1"]]}),
        json!({"type": "index", "index": 0}),
        json!({"type": "indices", "indices": [0]}),
        json!({"curves": ["c1"]}),
        json!({}),
    ] {
        let issues = contract.check(&json!({"distance": 5, "profiles": profiles}));
        assert_eq!(issues.len(), 1, "{profiles}: {issues:?}");
        let issue = issues.first().unwrap();
        assert_eq!(issue.path, "profiles");
        assert!(!issue.message.contains("offset_boundaries"), "{profiles}: {}", issue.message);
        // The diagnostic is useful to scripts only if its public examples actually parse.
        let examples: Vec<Value> = issue.message.split('`').skip(1).step_by(2).filter_map(|text| serde_json::from_str(text).ok()).collect();
        assert_eq!(examples.len(), 5, "{}", issue.message);
        for example in examples {
            let issues = contract.check(&json!({"distance": 5, "profiles": example}));
            assert!(issues.is_empty(), "example {example}: {issues:?}");
        }
    }
    for profiles in [
        json!({"offset_boundaries": ["a"]}),
        json!({"type": "offset_boundaries", "associations": ["a"]}),
        json!({"type": "curves", "offset_boundaries": ["a"]}),
    ] {
        assert!(contract.check(&json!({"distance": 5, "profiles": profiles})).is_empty());
    }
}

#[test]
fn unsupported_profile_objects_keep_the_design_in_every_check_mode() {
    let mut session = Session::default();
    session.execute("sketch.create", &json!({"plane": "xy", "name": "Ring"})).unwrap();
    session.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 10})).unwrap();
    session.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 6})).unwrap();
    session.execute("sketch.finish", &json!({})).unwrap();
    let design = session.doc.to_json();
    let undo = session.undo.len();
    for mode in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
        session.param_check = mode;
        for profiles in [json!({"type": "curves", "loops": [["c1"], ["c2"]]}), json!({"type": "index", "index": 0})] {
            let error = session
                .execute("solid.extrude", &json!({"sketch": "Ring", "distance": 3, "operation": "new", "profiles": profiles}))
                .unwrap_err()
                .to_string();
            assert!(error.contains("\"all\"") && error.contains("curves"), "{mode:?}: {error}");
            assert!(!error.contains("offset_boundaries"), "{mode:?}: {error}");
            assert_eq!(session.doc.to_json(), design);
            assert_eq!(session.undo.len(), undo);
        }
    }
}

#[test]
fn unknown_keys_get_suggestions() {
    let c = box_contract();
    let issues = c.check(&json!({"length": 5, "width": 5, "height": 5, "operaton": "cut", "colour": "red"}));
    assert_eq!(messages(&issues), vec!["unknown key `colour`", "unknown key `operaton`; did you mean `operation`?"]);
    assert_eq!(issues.iter().find(|i| i.path == "operaton").and_then(|i| i.suggestion.clone()), Some("operation".into()));
    // A hostile key is cut in the message.
    let issues = c.check(&json!({"length": 5, "width": 5, "height": 5, "k".repeat(100_000): 1}));
    assert_eq!(messages(&issues), vec![format!("unknown key `{}…`", "k".repeat(64))]);
    // Short keys get a suggestion only one edit away.
    let issues = TypedContract::<ExtrudeParams>::new().check(&json!({"distance": 5, "x": 1, "p0": 1, "ids": 1, "sid": "inside"}));
    assert_eq!(messages(&issues), vec!["unknown key `ids`", "unknown key `p0`", "unknown key `sid`; did you mean `side`?", "unknown key `x`"]);
}

#[test]
fn shape_problems_are_issues() {
    let c = box_contract();
    assert_eq!(messages(&c.check(&json!({"width": 5, "height": 5}))), vec!["`length` is required"]);
    assert_eq!(messages(&c.check(&json!({"length": true, "width": 5, "height": 5}))), vec!["`length` must be a number or an expression"]);
    // A number out of range or an over-long expression says which limit it broke (#4712).
    assert_eq!(messages(&c.check(&json!({"length": 1e9, "width": 5, "height": 5}))), vec!["`length` must be a number between -1e9 and 1e9"]);
    assert_eq!(messages(&c.check(&json!({"length": -2e12, "width": 5, "height": 5}))), vec!["`length` must be a number between -1e9 and 1e9"]);
    assert_eq!(
        messages(&c.check(&json!({"length": "1+".repeat(2049) + "1", "width": 5, "height": 5}))),
        vec!["`length` must be an expression of at most 4096 characters"]
    );
    assert_eq!(
        messages(&c.check(&json!({"length": 5, "width": 5, "height": 5, "corner": null}))),
        vec!["`corner` must be a point [x, y, z] of numbers or length expressions"]
    );
    assert_eq!(messages(&c.check(&json!({"length": 5, "width": 5, "height": 5, "name": 7}))), vec!["`name` must be text"]);
    let e = TypedContract::<ExtrudeParams>::new();
    assert_eq!(messages(&e.check(&json!({"distance": 5, "thin": "true"}))), vec!["`thin` must be true or false"]);
    // serde quotes the caller's value: split at the last ", expected ", and cap the message.
    assert_eq!(messages(&e.check(&json!({"distance": 5, "through_all": "x, expected y"}))), vec!["`through_all` must be true or false"]);
    let long = messages(&e.check(&json!({"distance": 5, "through_all": format!("{}, expected y", "a".repeat(100_000))})));
    assert_eq!(long, vec!["`through_all` must be true or false"]);
    assert_eq!(messages(&c.check(&json!([1, 2, 3]))), vec!["parameters must be an object"]);
    assert!(c.check(&json!(null)).is_empty(), "null is read as {{}}, which the handler then judges");
    let many: serde_json::Map<String, Value> = (0..70).map(|i| (format!("k{i}"), json!(1))).collect();
    assert!(messages(&c.check(&Value::Object(many))).iter().any(|m| m.starts_with("too many parameters")));
}

#[test]
fn present_null_is_refused_but_absent_is_fine() {
    let base = json!({"length": 5, "width": 5, "height": 5});
    assert!(box_contract().check(&base).is_empty());
    let c: TypedContract<ExtrudeParams> = TypedContract::new();
    assert!(c.check(&json!({"distance": 5})).is_empty());
    // `body` picks the placed instance `face` is read in (frames::to_local), so it is a key.
    assert!(c.check(&json!({"distance": 5, "face": [0, 0, 0], "body": "Part"})).is_empty());
    for key in ["sketch", "profiles", "faces", "face", "convention", "to", "from", "thin"] {
        let mut p = json!({"distance": 5});
        p[key] = Value::Null;
        assert_eq!(c.check(&p).len(), 1, "{key}: null");
    }
    // Keys today's reader treats `null` like absence stay optional.
    for key in ["taper", "taper2", "direction", "operation", "name"] {
        let mut p = json!({"distance": 5});
        p[key] = Value::Null;
        assert!(c.check(&p).is_empty(), "{key}: null");
    }
}

/// A type that words its own refusal (a key that must be an id or a name) marks the message with an
/// invisible control character, for the contract check to tell it from the parser's. Seven commands
/// read their request themselves and handed the marker on, so the refusal began with it.
#[test]
fn a_refusal_in_a_types_own_words_begins_with_no_control_character() {
    let cases = [
        ("file.import", json!({"path": 42}), "`path` is required"),
        ("frame.end_plate.inspect", json!({"feature": true}), "`feature` must be an id or name"),
        ("frame.end_plate.split", json!({"feature": true, "ends": [10, 10, 10]}), "`feature` must be an id or name"),
        ("route.check", json!({"from": null}), "a joint value must be a number or an expression"),
        ("parts.hole_size", json!({"family": 42}), "`family` is required (parts.library)"),
        ("parameters.group.assign", json!({"name": 42, "group": 10}), "`name` is required"),
        (
            "inspect.classify_points",
            json!({"body": "A", "points": [10, 10, 10], "face": null}),
            "a face is a point [x, y, z] on it, or its name from model.faces",
        ),
    ];
    let mut wrong = Vec::new();
    for (command, params, words) in cases {
        let message = new_session().execute(command, &params).unwrap_err().to_string();
        if message != format!("invalid parameters for `{command}`: {words}") {
            wrong.push(format!("{command} {params}: {message:?}"));
        }
    }
    assert!(wrong.is_empty(), "refusals that are not the type's own words, as they are:\n{}", wrong.join("\n"));
}

fn features(s: &Session) -> usize {
    s.doc.features.len()
}

#[test]
fn off_runs_the_handler_untouched() {
    let mut s = Session::default();
    assert_eq!(s.param_check, ParamCheck::Off);
    let r = s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operaton": "cut"}));
    let r = r.unwrap_or_else(|e| panic!("{e}"));
    assert!(r.get("param_warnings").is_none());
    assert_eq!(r["created_bodies"], json!(["Body1"]), "the typo is ignored, as before: a new body");
}

#[test]
fn warn_runs_and_reports() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let r = s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operaton": "cut"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["param_warnings"], json!(["unknown key `operaton`; did you mean `operation`?"]));
    assert_eq!(features(&s), 1);
    let r = s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]})).unwrap_or_else(|e| panic!("{e}"));
    assert!(r.get("param_warnings").is_none(), "a clean call carries no warnings");
}

#[test]
fn strict_refuses_and_leaves_the_design_alone() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    let e = s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operaton": "cut"})).err().map(|e| e.to_string());
    assert_eq!(e.as_deref(), Some("invalid parameters for `solid.box`: unknown key `operaton`; did you mean `operation`?"));
    assert_eq!(features(&s), 0);
    sketch_rectangle(&mut s);
    let before = features(&s);
    let e = s.execute("solid.extrude", &json!({"distance": 5, "tapper": "10 deg"})).err().map(|e| e.to_string());
    assert_eq!(e.as_deref(), Some("invalid parameters for `solid.extrude`: unknown key `tapper`; did you mean `taper`?"));
    let e = s.execute("solid.extrude", &json!({"distance": 5, "operation": 5})).err().map(|e| e.to_string());
    assert!(e.as_deref().is_some_and(|e| e.contains("`operation` must be one of")), "{e:?}");
    assert_eq!(features(&s), before);
    s.execute("solid.extrude", &json!({"distance": 5, "direction": "symmetric"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(features(&s), before + 1);
}

#[test]
fn nested_runs_are_checked_too() {
    let mut s = Session::default();
    sketch_rectangle(&mut s);
    s.execute("solid.extrude", &json!({"distance": 5, "name": "Slab"})).unwrap_or_else(|e| panic!("{e}"));
    s.param_check = ParamCheck::Strict;
    let e = s
        .execute("timeline.redefine", &json!({"feature": "Slab", "command": "solid.extrude", "params": {"distance": 8, "directon": "symmetric"}}))
        .err()
        .map(|e| e.to_string());
    assert!(e.as_deref().is_some_and(|e| e.contains("unknown key `directon`; did you mean `direction`?")), "{e:?}");
}

#[test]
fn the_level_survives_a_new_design() {
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    s.execute("file.new", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(s.param_check, ParamCheck::Strict);
    assert_eq!(s.scratch().param_check, ParamCheck::Strict);
}

#[test]
fn issues_are_read_from_the_commands_own_contract() {
    let issues = super::issues("solid.box", &json!({"length": 1, "width": 1, "height": 1, "operaton": "cut"}));
    assert_eq!(messages(&issues), ["unknown key `operaton`; did you mean `operation`?"]);
    assert_eq!(issues, box_contract().check(&json!({"length": 1, "width": 1, "height": 1, "operaton": "cut"})));
    // No contract, or no such command: nothing to say. The first command without a contract
    // stands for them all, so converting a command doesn't break this.
    if let Some(c) = crate::cmd::command_specs().into_iter().find(|c| c.contract.is_none()) {
        assert!(super::issues(c.id, &json!({"nonsense": 1})).is_empty(), "{}", c.id);
    }
    assert!(super::issues("no.such", &json!({"nonsense": 1})).is_empty());
}

#[test]
fn a_level_is_read_back_from_its_name() {
    for level in ParamCheck::ALL {
        assert_eq!(ParamCheck::parse(level.name()), Some(level));
    }
}

#[test]
fn ui_prefs_browser_scroll_wheel_schema_lists_supported_modes() {
    use super::ui_prefs::{BrowserScrollWheel, PrefsParams};
    let schema = input_schema_for::<PrefsParams>();
    let schema = schema.as_value();
    assert!(schema["properties"]["browser_scroll_wheel"].is_object());
    for (id, expected) in
        [("automatic", BrowserScrollWheel::Automatic), ("always_zoom", BrowserScrollWheel::AlwaysZoom), ("always_pan", BrowserScrollWheel::AlwaysPan)]
    {
        let value = json!({"browser_scroll_wheel":id});
        let parsed = serde_json::from_value::<PrefsParams>(value.clone()).unwrap();
        assert_eq!(parsed.browser_scroll_wheel, Some(expected));
        assert!(conforms(schema, schema, &value), "{value}");
    }
    assert_eq!(serde_json::from_value::<PrefsParams>(json!({})).unwrap().browser_scroll_wheel, None);
    for invalid in [json!("future"), json!(42), json!(true), json!(null)] {
        let value = json!({"browser_scroll_wheel":invalid});
        assert!(serde_json::from_value::<PrefsParams>(value.clone()).is_err());
        assert!(!conforms(schema, schema, &value), "{value}");
    }
}

#[test]
fn ui_prefs_theme_options_input_schema_covers_updates_and_resets() {
    use super::ui_prefs::PrefsParams;
    let schema = input_schema_for::<PrefsParams>();
    let schema = schema.as_value();
    assert!(schema["properties"]["theme_options"].is_object());
    for value in [
        json!({}),
        json!({"theme_options":{}}),
        json!({"theme_options":{"a":{}}}),
        json!({"theme_options":{"a":{"enabled":true,"amount":3.5,"style":"cool","reset":null}},"theme":"a"}),
    ] {
        assert!(serde_json::from_value::<PrefsParams>(value.clone()).is_ok(), "{value}");
        assert!(conforms(schema, schema, &value), "{value}");
    }
    for value in [
        json!({"theme_options":null}),
        json!({"theme_options":[]}),
        json!({"theme_options":{"a":true}}),
        json!({"theme_options":{"a":{"enabled":{}}}}),
        json!({"theme_options":{"a":{"amount":[]}}}),
    ] {
        assert!(serde_json::from_value::<PrefsParams>(value.clone()).is_err(), "{value}");
    }
}

#[test]
fn ui_prefs_theme_options_output_schema_matches_serialized_reply() {
    use super::ui_prefs::*;
    let options = ThemeOptionsReply {
        theme_option_defs: vec![
            ThemeOptionDef {
                id: "enabled".into(),
                kind: ThemeOptionKind::Bool { default: false },
                label: "Enabled".into(),
                help: String::new(),
                parent: None,
                advanced: false,
                section: None,
                standard: false,
                available: true,
                reason: None,
            },
            ThemeOptionDef {
                id: "blur".into(),
                kind: ThemeOptionKind::Range { default: 0.0, min: 0.0, max: 100.0, step: 1.0, unit: Some("px".into()) },
                label: "blur".into(),
                help: String::new(),
                parent: None,
                advanced: false,
                section: None,
                standard: true,
                available: false,
                reason: Some("not implemented".into()),
            },
            ThemeOptionDef {
                id: "style".into(),
                kind: ThemeOptionKind::Choice { default: "warm".into(), values: vec![ThemeChoice { id: "warm".into(), label: "Warm".into() }] },
                label: "Style".into(),
                help: String::new(),
                parent: Some("enabled".into()),
                advanced: true,
                section: Some("Details".into()),
                standard: false,
                available: true,
                reason: None,
            },
        ],
        theme_option_values: [
            ("enabled".into(), ThemeOptionValue::Bool(true)),
            ("blur".into(), ThemeOptionValue::Num(0.0)),
            ("style".into(), ThemeOptionValue::Choice("warm".into())),
        ]
        .into(),
        theme_option_notices: vec![ThemeOptionNotice { id: "removed".into(), kind: ThemeOptionNoticeKind::UnknownOption }],
        theme_accent: None,
    };
    let reply = PrefsReply { options, settings: [("theme".into(), json!("a")), ("theme_options".into(), json!({"a":{"enabled":true}}))].into() };
    let value = serde_json::to_value(&reply).unwrap();
    let schema = output_schema_for::<PrefsReply>();
    let schema = schema.as_value();
    for field in ["theme_option_defs", "theme_option_values", "theme_option_notices"] {
        assert!(schema["properties"][field].is_object(), "{schema}");
    }
    assert!(conforms(schema, schema, &value), "{schema}\n{value}");
    assert_eq!(serde_json::to_value(serde_json::from_value::<PrefsReply>(value.clone()).unwrap()).unwrap(), value);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_recorder_keeps_a_bounded_number_of_signatures() {
    use super::record::tally;
    let mut seen = std::collections::HashMap::new();
    // Lines are due at counts 1, 2, 4, …
    assert_eq!(tally(&mut seen, "a".into(), 2), Some((false, 1)));
    assert_eq!(tally(&mut seen, "a".into(), 2), Some((false, 2)));
    assert_eq!(tally(&mut seen, "a".into(), 2), None);
    assert_eq!(tally(&mut seen, "b".into(), 2), Some((false, 1)));
    // Full: new signatures are counted under one entry; known ones still count.
    assert_eq!(tally(&mut seen, "c".into(), 2), Some((true, 1)));
    assert_eq!(tally(&mut seen, "d".into(), 2), Some((true, 2)));
    assert_eq!(tally(&mut seen, "a".into(), 2), Some((false, 4)));
    assert_eq!(seen.len(), 3);
}

/// The profiles schema and the contract agree on every listed case; the schema is deliberately
/// narrower on non-text curve ids and loops past the outer one (and describes the app's
/// `whole_boundaries` selection only by its `type`).
#[test]
fn the_profiles_schema_matches_the_contract() {
    let root = input_schema_for::<ExtrudeParams>();
    let root = root.as_value();
    let node = &root["properties"]["profiles"];
    let accepted = |v: &Value| parse::<ProfilesParam>(v.clone()).is_some();
    for v in [
        json!(3),
        json!(-1),
        json!([]),
        json!([0, 1]),
        json!([0, {"point": [1, 2]}]),
        json!([{"point": [1, 2]}, {"point": [3, 4]}]),
        json!([{"point": [1e9, 2]}]),
        json!([["l1"]]),
        json!([[]]),
        json!([{"curves": "l1"}, ["l2"]]),
        json!([{"curves": []}]),
        json!([{"loops": []}]),
        json!([{"loops": [5]}]),
        json!([{"loops": [{"curves": ["l1"]}]}]),
        json!({}),
        json!({"offset_boundaries": ["a"]}),
        json!({"offset_boundaries": []}),
        json!({"offset_boundaries": ["a", "a"]}),
        json!({"type": "offset_boundaries", "associations": ["a", "b"]}),
        json!({"type": "drawn_material"}),
        json!({"type": "drawn_material", "loops": []}),
        json!({"type": "drawn_material", "offset_boundaries": ["a"]}),
        json!({"type": "drawn_material_filled"}),
        json!({"type": "drawn_material_filled", "loops": []}),
        json!({"type": "drawn_material_filled", "offset_boundaries": ["a"]}),
        json!({"type": "something"}),
        serde_json::from_str("18446744073709551616").unwrap_or_default(),
        // The helper's precedence: all items with `point` are points; `curves` before `loops`;
        // `offset_boundaries` before `type`.
        json!([{"point": null, "curves": ["l1"]}]),
        json!([{"point": [1, 2], "curves": ["l1"]}]),
        json!([{"curves": [], "loops": [{"curves": ["l1"]}]}]),
        json!([{"point": [0, 0], "curves": ["l1"]}, ["l2"]]),
        json!([{"point": [1, 2], "curves": ["a"]}, {"curves": ["b"]}]),
        json!([{"point": [0, 0], "loops": [{"curves": ["l1"]}]}, {"curves": "l2"}]),
        json!({"type": "offset_boundaries", "associations": ["a"], "offset_boundaries": []}),
        // Lists that mix forms.
        json!([{"curves": ["l1"]}, {"point": [1, 2]}]),
        json!([["l1"], 0, {"loops": [{"curves": ["l2"]}]}]),
        json!([0, {"point": "x"}]),
        json!([0, {"point": null}]),
        json!([0, {"point": [1, 2], "curves": []}]),
        json!([0, {"point": [1, 2], "loops": [{"curves": ["l1"]}]}]),
        json!([0, {}]),
        json!([0, -1]),
        json!([0, "l1"]),
        json!([0, [[]]]),
        json!([{"point": [0, 0], "curves": ["l1"]}, {"point": [1, 2]}]),
    ] {
        assert_eq!(conforms(root, node, &v), accepted(&v), "{v}");
    }
    for count in [0, 133, 1024, 1025] {
        let v = json!({"type":"sided_curves", "loops":vec![json!([{"curve":"c1","side":"inside"}]); count]});
        assert_eq!(accepted(&v), (1..=1024).contains(&count), "{count} sided profiles");
        assert_eq!(conforms(root, node, &v), accepted(&v), "{count} sided profiles");
    }
    // An index is bounded to what the helper reads as a u64. (`conforms` refuses 2^64 above on
    // type alone, so the bound itself is checked here.)
    let index = |b: &Value| b.get("type") == Some(&json!("integer"));
    let bounds: Vec<&Value> = root["$defs"]["Profiles"]["anyOf"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|b| [b, &b["items"]])
        .filter(|b| index(b))
        .map(|b| &b["maximum"])
        .collect();
    assert_eq!(bounds, [&json!(u64::MAX), &json!(u64::MAX)]);
    // Where the schema is deliberately narrower: non-text ids and loops past the outer one.
    for v in [json!([["l1", 5]]), json!([{"loops": [{"curves": ["l1"]}, 5]}])] {
        assert!(accepted(&v) && !conforms(root, node, &v), "{v}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn recorder_lines_have_the_documented_shape() {
    let l = super::record::line("solid.box", &["unknown key `x`"], "ok", "a_test", 4, &json!({"x": "y".repeat(5000)}));
    let keys: Vec<&str> = l.as_object().into_iter().flat_map(|o| o.keys().map(String::as_str)).collect();
    assert_eq!(keys, ["command", "count", "issues", "outcome", "sample_params", "source"]);
    assert_eq!((l["command"].clone(), l["count"].clone(), l["outcome"].clone()), (json!("solid.box"), json!(4), json!("ok")));
    assert!(l["sample_params"].as_str().is_some_and(|s| s.len() <= 1024 + "…".len() && s.ends_with('…')), "{l}");
    // A strict refusal is told apart from a handler's error.
    use super::record::outcome_text;
    assert_eq!(outcome_text(None), "refused");
    assert_eq!(outcome_text(Some(&Ok(json!({})))), "ok");
    assert_eq!(outcome_text(Some(&Err(crate::EngineError::Other("boom".into())))), "error: boom");
    // The recorder is on exactly when built with `param-audit` and the variable names a directory.
    let set = std::env::var_os("SOLIDCRAFT_PARAM_AUDIT").is_some_and(|v| !v.is_empty());
    assert_eq!(super::record::enabled(), cfg!(feature = "param-audit") && set);
}

/// Every `default` in the input schemas is a value its own property schema allows.
#[test]
fn schema_defaults_are_valid() {
    let contracts: Vec<_> = crate::cmd::command_specs().into_iter().filter_map(|c| c.contract).collect();
    assert!(contracts.len() >= 3);
    for c in contracts {
        let root = c.input_schema();
        let root = root.as_value();
        for (key, property) in root["properties"].as_object().into_iter().flatten() {
            if let Some(d) = property.get("default") {
                assert!(conforms(root, property, d), "`{key}`: default {d} doesn't match {property}");
            }
        }
    }
}

/// The expression schema's "not blank" pattern uses exactly the whitespace Rust's `trim` does.
#[test]
fn the_blank_pattern_matches_trim() {
    let listed = |c: char| super::types::WHITESPACE.iter().any(|&(a, b)| (a..=b).contains(&c));
    for c in (0..=0x10_ffff).filter_map(char::from_u32) {
        assert_eq!(listed(c), c.is_whitespace(), "U+{:04X}", c as u32);
    }
    assert_eq!(super::types::not_blank_pattern(), r"[^\u0009-\u000d\u0020\u0085\u00a0\u1680\u2000-\u200a\u2028-\u2029\u202f\u205f\u3000]");
    assert!(parse::<LengthExpr>(json!("\u{85}")).is_none() && parse::<LengthExpr>(json!("\u{feff}")).is_some());
}

/// A handler-worded message for a key the handler ignores stays bounded in a warning.
#[test]
fn long_values_in_handler_messages_are_capped() {
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    sketch_rectangle(&mut s);
    let r = s.execute("solid.extrude", &json!({"distance": 5, "side": "x".repeat(1_000_000)})).unwrap_or_else(|e| panic!("{e}"));
    let w = r["param_warnings"][0].as_str().unwrap_or_default();
    assert!(w.starts_with("unknown side `xxx") && w.len() <= 4096 + "…".len(), "{} bytes", w.len());
}

/// A refusal that lists what a command takes gives the whole list, at every checking level; only
/// the caller's own word or key is cut.
#[test]
fn a_refusal_keeps_its_whole_list_of_accepted_names() {
    let long = "x".repeat(100_000);
    let calls = [
        ("drawing.create", json!({"first_sheet_paper": {"size": {"standard": "A3"}}}), "`a3`", "`a4x9`"),
        ("drawing.create", json!({"first_sheet_paper": {"size": {"standard": long}}}), "xxx…", "`a4x9`"),
        ("drawing.view.edit", json!({"view": "View1", "set": {"scal": 2}}), "`scale`", "`name`"),
        ("drawing.view.edit", json!({"view": "View1", "set": {long.as_str(): 2}}), "xxx…", "`name`"),
    ];
    for level in [ParamCheck::Off, ParamCheck::Strict] {
        for (command, params, has, last) in &calls {
            let mut s = Session { param_check: level, ..Session::default() };
            // A view is edited only with a drawing open.
            sketch_rectangle(&mut s);
            s.execute("solid.extrude", &json!({"distance": 5})).unwrap();
            s.execute("drawing.create", &json!({})).unwrap();
            let e = s.execute(command, params).map(|v| v.to_string()).unwrap_err().to_string();
            assert!(e.contains(has) && e.ends_with(last), "{level:?} {command}: {e}");
            assert!(e.len() < 2000, "{level:?} {command}: {} bytes", e.len());
        }
    }
    // A refusal that lists no names of the parser's is cut as one, whatever the caller wrote in it.
    let issues = super::issues("pointcloud.insert", &json!({"path": "a.xyz", "units": format!("m, expected {long}")}));
    let e = issues.first().map(|i| i.message.as_str()).unwrap_or_default();
    assert!(e.starts_with("`units` must be one of") && e.ends_with('…') && e.len() < 400, "{} bytes", e.len());
}

/// The pick types accept what the pick readers accept. (Comparing a type with the helper it
/// calls only guards against the two drifting apart; the schema comparisons and the handler
/// tests below are the real checks.)
#[test]
fn face_and_edge_refs_match_the_pick_readers() {
    let long = "f".repeat(513);
    // 171 three-byte characters are 513 bytes, too long for the reader; the schema's maxLength
    // counts characters, so it can't say this.
    let wide = "面".repeat(171);
    let face_schema = input_schema_for::<FaceRef>();
    let face_schema = face_schema.as_value();
    let edge_schema = input_schema_for::<EdgeRef>();
    let edge_schema = edge_schema.as_value();
    for v in [
        json!([1, 2, 3]),
        json!({"x": 1, "y": 2, "z": 3}),
        json!({"point": [1, 2, 3]}),
        json!({"point": {"x": 1, "y": 2, "z": 3}}),
        json!({"x": "a", "point": [1, 2, 3]}),
        json!("F3:1"),
        json!(""),
        json!(long),
        json!([1, 2]),
        json!([1e9, 0, 0]),
        json!({"point": [1, 2]}),
        json!({"body": "A", "index": 0}),
        json!({"body": "A", "index": u64::MAX}),
        json!({"body": "A", "index": -1}),
        json!({"body": 5, "index": 0}),
        json!({"body": "A"}),
        json!({"point": "x", "body": "A", "index": 2}),
        json!(null),
        json!(5),
        json!(true),
    ] {
        let face = crate::cmd::face_ref_form(&v).is_ok();
        assert_eq!(parse::<FaceRef>(v.clone()).is_some(), face, "{v}");
        assert_eq!(conforms(face_schema, face_schema, &v), face, "face {v}");
        let edge = crate::cmd::edge_ref_form(&v).is_ok();
        assert_eq!(parse::<EdgeRef>(v.clone()).is_some(), edge, "{v}");
        assert_eq!(conforms(edge_schema, edge_schema, &v), edge, "edge {v}");
    }
    // Where the schemas can't follow the readers: a name's cap is in bytes, and an index of
    // `1.0`, which the reader refuses, is an integer to JSON Schema (`conforms` reads integers
    // as serde does, so it agrees with the reader here; a standard validator would not).
    assert!(parse::<FaceRef>(json!(wide)).is_none() && conforms(face_schema, face_schema, &json!(wide)));
    assert!(parse::<EdgeRef>(json!({"body": "A", "index": 1.0})).is_none());
    assert_eq!(edge_schema["anyOf"][2]["properties"]["index"]["type"], "integer");
    assert_eq!(parse::<EdgeRef>(json!({"body": "A", "index": 4})), Some(EdgeRef::Index { body: "A".into(), index: 4 }));
    assert_eq!(parse::<FaceRef>(json!({"point": [1, 2, 3]})), Some(FaceRef::Point(cad_values::Vec3::new(1.0, 2.0, 3.0))));
}

/// The pick lists take 1 to 4096 faces ([`crate::schema::MAX_FACE_PICKS`], #28161) and 1 to
/// 4096 edges ([`crate::schema::MAX_EDGE_PICKS`], #35335), as `face_points` and `edge_points` do,
/// and so do their schemas.
#[test]
fn pick_lists_match_the_list_readers() {
    let faces = input_schema_for::<FaceRefs>();
    let faces = faces.as_value();
    let edges = input_schema_for::<EdgeRefs>();
    let edges = edges.as_value();
    let point = json!([1, 2, 3]);
    for (v, accepted) in [
        (json!([point]), true),
        (json!(vec![point.clone(); 1000]), true),
        (json!([point, {"point": [4, 5, 6]}]), true),
        (json!([]), false),
        (json!([point, [1, 2]]), false),
        (json!(point), false),
        (json!(null), false),
        (json!("F1"), false),
    ] {
        assert_eq!(parse::<FaceRefs>(v.clone()).is_some(), accepted, "{v}");
        assert_eq!(conforms(faces, faces, &v), accepted, "faces {v}");
        assert_eq!(parse::<EdgeRefs>(v.clone()).is_some(), accepted, "{v}");
        assert_eq!(conforms(edges, edges, &v), accepted, "edges {v}");
    }
    // The first list longer than each limit is refused, and the longest is taken.
    let face_limit = crate::schema::MAX_FACE_PICKS;
    let edge_limit = crate::schema::MAX_EDGE_PICKS;
    assert_eq!(edge_limit, face_limit);
    for (n, face, edge) in [(1001, true, true), (edge_limit, true, true), (edge_limit + 1, false, false)] {
        let v = json!(vec![point.clone(); n]);
        assert_eq!(parse::<FaceRefs>(v.clone()).is_some(), face, "{n} faces");
        assert_eq!(conforms(faces, faces, &v), face, "{n} faces in the schema");
        assert_eq!(parse::<EdgeRefs>(v.clone()).is_some(), edge, "{n} edges");
        assert_eq!(conforms(edges, edges, &v), edge, "{n} edges in the schema");
    }
    assert_eq!(faces["maxItems"], face_limit);
    assert_eq!(edges["maxItems"], edge_limit);
    // Names are faces, not edges; `{body, index}` is an edge, not a face.
    let mixed = json!(["F1", {"body": "A", "index": 0}]);
    assert!(parse::<FaceRefs>(json!(["F1"])).is_some() && parse::<EdgeRefs>(json!(["F1"])).is_none());
    assert!(parse::<FaceRefs>(mixed.clone()).is_none() && !conforms(faces, faces, &mixed));
    assert_eq!(parse::<EdgeRefs>(json!([{"body": "A", "index": 0}])).map(|e| e.0.len()), Some(1));
}

#[test]
fn sketch_refs_match_sketch_id() {
    let schema = input_schema_for::<SketchRef>();
    let schema = schema.as_value();
    for v in [json!(3), json!(2.5), json!(-1), json!("Profile"), json!(""), json!(null), json!(true), json!([1]), json!({"id": 1})] {
        let sketch = crate::cmd::sketch_key(Some(&v));
        assert_eq!(parse::<SketchRef>(v.clone()).map(|s| s.0), sketch, "{v}");
        assert_eq!(conforms(schema, schema, &v), sketch.is_some(), "{v}");
    }
}

/// A contract built from the shared types, as a converted feature command's would be: the pick
/// keys refuse `null`, as their readers do.
#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
#[allow(dead_code)]
struct Probe {
    radius: LengthExpr,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "FaceRefs")]
    faces: Option<FaceRefs>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "EdgeRefs")]
    edges: Option<EdgeRefs>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "SketchRef")]
    path_sketch: Option<SketchRef>,
    #[serde(flatten, deserialize_with = "feature_common")]
    common: FeatureCommon,
}

#[test]
fn feature_common_flattens_into_a_contract() {
    let c = TypedContract::<Probe>::new();
    assert_keys(input_schema_for::<Probe>(), &["body_name", "body_names", "edges", "faces", "name", "participants", "path_sketch", "radius"]);
    let ok = c.check(&json!({"radius": 1, "name": "Round", "body_name": "B", "body_names": ["B", "C"], "participants": "A"}));
    assert!(ok.is_empty(), "{ok:?}");
    assert!(c.check(&json!({"radius": 1, "name": null, "participants": null})).is_empty(), "null is absent, as for `str_`");
    let parsed: Option<Probe> = parse(json!({"radius": 1, "name": "Round", "participants": ["A", "B"]}));
    assert_eq!(parsed.map(|p| p.common.participants), Some(Some(StringList(vec!["A".into(), "B".into()]))));
    // Messages and paths name the key, as for the parent's own fields.
    for (p, path, message) in [
        (json!({"radius": 1, "name": 5}), "name", "`name` must be text"),
        (json!({"radius": 1, "body_name": [1]}), "body_name", "`body_name` must be text"),
        (json!({"radius": 1, "participants": 5}), "participants", "`participants` must be a name or a list of names"),
        (json!({"radius": 1, "body_names": vec!["x"; 10_001]}), "body_names", "`body_names` must have at most 10000 items"),
        (json!({"radius": 1, "bodyname": "x"}), "bodyname", "unknown key `bodyname`; did you mean `body_name`?"),
        (json!({"radius": 1, "faces": null}), "faces", "`faces` must be a list of points or face names"),
        (json!({"radius": 1, "edges": null}), "edges", "`edges` must be a list"),
        (json!({"radius": 1, "path_sketch": null}), "path_sketch", "`path_sketch` must be a sketch id or name"),
        (json!({"name": "x"}), "radius", "`radius` is required"),
        // The flattened keys are read after the parent's own, whatever their order.
        (json!({"name": 5}), "radius", "`radius` is required"),
        (json!({"body_name": 5, "radius": true}), "radius", "`radius` must be a number or an expression"),
    ] {
        let issues = c.check(&p);
        assert_eq!(messages(&issues), vec![message], "{p}");
        assert_eq!(issues.first().map(|i| i.path.as_str()), Some(path), "{p}");
    }
}

/// A flattened `FeatureCommon`'s errors are located below wherever its parent is.
#[test]
fn feature_common_errors_keep_their_place() {
    #[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
    #[allow(dead_code)]
    struct Outer {
        options: Probe,
        #[serde(default)]
        list: Vec<Probe>,
    }
    let c = TypedContract::<Outer>::new();
    let probe = json!({"radius": 1});
    for (p, path, message) in [
        (json!({"options": {"radius": 1, "name": 5}}), "options.name", "`options.name` must be text"),
        (
            json!({"options": probe, "list": [probe, {"radius": 1, "participants": 5}]}),
            "list[1].participants",
            "`list[1].participants` must be a name or a list of names",
        ),
        (json!({"options": probe, "list": [{"radius": 1, "faces": []}]}), "list[0].faces", "select 1…4096 faces, not 0"),
    ] {
        let issues = c.check(&p);
        assert_eq!(messages(&issues), vec![message], "{p}");
        assert_eq!(issues.first().map(|i| i.path.as_str()), Some(path), "{p}");
    }
}

/// The pick types refuse what the handlers refuse, with the handlers' messages.
#[test]
fn shared_types_keep_the_handlers_messages() {
    let c = TypedContract::<Probe>::new();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap_or_else(|e| panic!("{e}"));
    sketch_rectangle(&mut s);
    for (id, p, probe) in [
        ("solid.shell", json!({"thickness": 1, "faces": 5}), json!({"faces": 5})),
        ("solid.shell", json!({"thickness": 1, "faces": null}), json!({"faces": null})),
        // `solid.shell` takes no faces (a closed hollow body); the draft refuses them.
        ("solid.draft", json!({"angle": 1, "faces": []}), json!({"faces": []})),
        ("solid.shell", json!({"thickness": 1, "faces": [true]}), json!({"faces": [true]})),
        ("solid.shell", json!({"thickness": 1, "faces": [""]}), json!({"faces": [""]})),
        ("solid.fillet", json!({"radius": 1, "edges": {}}), json!({"edges": {}})),
        (
            "solid.fillet",
            json!({"radius": 1, "edges": vec![[0, 0, 0]; crate::schema::MAX_EDGE_PICKS + 1]}),
            json!({"edges": vec![[0, 0, 0]; crate::schema::MAX_EDGE_PICKS + 1]}),
        ),
        ("solid.fillet", json!({"radius": 1, "edges": [[1, 2]]}), json!({"edges": [[1, 2]]})),
        ("solid.fillet", json!({"radius": 1, "edges": [{"body": "Body1", "index": "0"}]}), json!({"edges": [{"body": "Body1", "index": "0"}]})),
        ("solid.sweep", json!({"path_sketch": true, "path": ["l1"]}), json!({"path_sketch": true})),
        ("solid.sweep", json!({"path_sketch": null, "path": ["l1"]}), json!({"path_sketch": null})),
    ] {
        let mut probe = probe;
        probe["radius"] = json!(1);
        let issue = messages(&c.check(&probe)).into_iter().next().unwrap_or_default();
        let today = s.execute(id, &p).err().map(|e| e.to_string());
        assert_eq!(today, Some(crate::params::bad(id, issue).to_string()), "{id} {p}");
    }
}

/// The lookups that follow the shape checks the pick types share with the handlers: picks
/// by `{body, index}` and sketches by name still find the design, and still fail in order, one
/// pick at a time.
#[test]
fn picks_are_still_looked_up_one_at_a_time() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap_or_else(|e| panic!("{e}"));
    let error = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_default();
    let fillet = |edges: Value| json!({"radius": 1, "edges": edges});
    assert_eq!(
        error(&mut s, "solid.fillet", fillet(json!([{"body": "Nope", "index": 0}, [1, 2]]))),
        "invalid parameters for `solid.fillet`: no body `Nope`"
    );
    assert_eq!(
        error(&mut s, "solid.fillet", fillet(json!([{"body": "Body1", "index": 999}]))),
        "invalid parameters for `solid.fillet`: Body1 has no edge 999"
    );
    let far = error(&mut s, "solid.fillet", fillet(json!([[100, 100, 100], [1, 2]])));
    assert!(far.starts_with("invalid parameters for `solid.fillet`: edge pick 1 of 2: no edge at [100, 100, 100]"), "{far}");
    // In a long list the refusal says which entry it is, not only where (#26245); a lone pick
    // needs no number.
    let second = error(&mut s, "solid.fillet", fillet(json!([{"body": "Body1", "index": 0}, [100, 100, 100], [1, 2]])));
    assert!(second.starts_with("invalid parameters for `solid.fillet`: edge pick 2 of 3: no edge at [100, 100, 100]"), "{second}");
    let lone = error(&mut s, "solid.fillet", fillet(json!([[100, 100, 100]])));
    assert!(lone.starts_with("invalid parameters for `solid.fillet`: no edge at [100, 100, 100]"), "{lone}");
    let unknown = error(&mut s, "solid.shell", json!({"thickness": 1, "faces": ["NoSuchFace"]}));
    assert!(!unknown.is_empty());
    assert_eq!(error(&mut s, "solid.shell", json!({"thickness": 1, "faces": ["NoSuchFace", true]})), unknown, "the name is looked up first");
    sketch_rectangle(&mut s);
    assert_eq!(
        error(&mut s, "solid.sweep", json!({"path_sketch": "Nope", "path": ["l1"]})),
        "invalid parameters for `solid.sweep`: no sketch `Nope`"
    );
    assert_eq!(error(&mut s, "solid.extrude", json!({"distance": 5, "sketch": "Nope"})), "invalid parameters for `solid.extrude`: no sketch `Nope`");
    let r = s.execute("solid.fillet", &fillet(json!([{"body": "Body1", "index": 0}]))).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["changed_bodies"], json!(["Body1"]), "{r}");
}

/// A reference is accepted as `construct::geo` reads it before it looks anything up, and its
/// schema says the same, the first form that fits deciding, apart from what a schema can't say
/// (below).
#[test]
fn references_match_the_reference_reader() {
    let schema = input_schema_for::<GeoRefParam>();
    let schema = schema.as_value();
    for (v, accepted) in [
        (json!({"face": [1, 2, 3]}), true),
        (json!({"edge": {"x": 1, "y": 2, "z": 3}}), true),
        (json!({"edge": [1, 2, 3], "snap": "middle"}), true),
        (json!({"edge": [1, 2, 3], "snap": "end"}), false),
        // An edge refused for its `snap` is not read as what else is given, whichever that is.
        (json!({"edge": [1, 2, 3], "snap": "end", "vertex": [1, 2, 3]}), false),
        (json!({"edge": [1, 2, 3], "snap": null, "vertex": [1, 2, 3]}), false),
        (json!({"edge": [1, 2, 3], "snap": "end", "sketch": 3, "point": "p1"}), false),
        (json!({"edge": [1, 2, 3], "snap": "end", "point": [1, 2, 3]}), false),
        (json!({"edge": [1, 2, 3], "snap": "end", "plane": "XY"}), false),
        (json!({"edge": [1, 2, 3], "snap": "end", "axis": "X"}), false),
        (json!({"edge": [1, 2, 3], "snap": "end", "construct_point": "P"}), false),
        (json!({"edge": [1, 2, 3], "snap": "middle", "vertex": [1, 2, 3]}), true),
        (json!({"face": [1, 2, 3], "edge": [1, 2, 3], "snap": "end"}), true),
        (json!({"edge": "E1", "snap": "end", "vertex": [1, 2, 3]}), true),
        (json!({"vertex": [1, 2, 3], "body": "Body1"}), true),
        (json!({"face": "F1", "edge": [1, 2, 3]}), true),
        (json!({"face": [1e9, 0, 0]}), false),
        (json!({"type": "point", "p": [1, 2, 3]}), true),
        (json!({"type": "origin"}), true),
        (json!({"type": "bogus"}), false),
        (json!({"type": null, "face": [1, 2, 3]}), false),
        (json!({"sketch": 3, "point": "p1"}), true),
        (json!({"sketch": "Guide", "curve": "l1"}), true),
        (json!({"sketch": 2.5, "point": [1, 2], "curve": "l1"}), true),
        (json!({"sketch": true, "point": "p1"}), false),
        (json!({"sketch": 3}), false),
        (json!({"sketch": null, "point": [1, 2, 3]}), false),
        (json!({"point": [1, 2, 3]}), true),
        (json!({"point": "p1"}), false),
        (json!({"plane": "XY"}), true),
        (json!({"plane": 4}), true),
        (json!({"plane": -4}), false),
        (json!({"plane": {"normal": [0, 0, 1]}}), true),
        (json!({"plane": {"origin": ["w", 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}), true),
        (json!({"plane": {"x_dir": [1, 0, 0]}}), false),
        (json!({"plane": {"origin": [0, 0], "normal": [0, 0, 1]}}), false),
        (json!({"plane": 2.5, "axis": "X"}), false),
        (json!({"point": [1, 2, 3], "plane": 2.5}), true),
        (json!({"axis": "X"}), true),
        (json!({"axis": "o:2/3/origin/X"}), true),
        (json!({"axis": 1, "construct_point": "P"}), true),
        (json!({"construct_point": "P"}), true),
        (json!({"construct_point": "o:2/3/origin/O"}), true),
        (json!({"construct_point": 1}), false),
        (json!("Shelf"), true),
        (json!(""), true),
        (json!(5), false),
        (json!(null), false),
        (json!([1, 2, 3]), false),
        (json!({}), false),
    ] {
        let form = match crate::cmd::geo_form(&v) {
            Ok(crate::cmd::GeoForm::Sketch { sketch, part }) => crate::cmd::sketch_key(Some(sketch)).is_some() && part.is_some(),
            Ok(crate::cmd::GeoForm::Plane(plane)) => parse::<PlaneParam>(plane.clone()).is_some(),
            form => form.is_ok(),
        };
        assert_eq!(form, accepted, "reader {v}");
        assert_eq!(parse::<GeoRefParam>(v.clone()).is_some(), accepted, "{v}");
        assert_eq!(conforms(schema, schema, &v), accepted, "schema {v}");
    }
    // Where the schema can't follow the reader: a saved reference is read whole by serde, and an
    // explicit plane's directions must make a plane.
    for v in [json!({"type": "face", "at": "x"}), json!({"plane": {"normal": [0, 0, 0]}})] {
        assert!(parse::<GeoRefParam>(v.clone()).is_none() && conforms(schema, schema, &v), "{v}");
    }
}

/// A plane is accepted as `features::plane_param` reads it before it looks anything up, and
/// so is a plane or face `base` (a face as `sketch::face::capture` reads it); their schemas say
/// the same, apart from directions that don't make a plane.
#[test]
fn planes_match_the_plane_readers() {
    let plane = input_schema_for::<PlaneParam>();
    let plane = plane.as_value();
    let base = input_schema_for::<PlaneOrFace>();
    let base = base.as_value();
    let face = |extra: Value| {
        let mut v = json!({"face": [1, 2, 3]});
        if let (Some(v), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
            v.extend(extra.clone());
        }
        v
    };
    for (v, as_plane, as_base) in [
        (json!("XY"), true, true),
        (json!("anything"), true, true),
        (json!(7), true, true),
        (json!(u64::MAX), true, true),
        (json!(-7), false, false),
        (json!(7.5), false, false),
        (json!(true), false, false),
        (json!(null), false, false),
        (json!([0, 0, 1]), false, false),
        (json!({}), false, false),
        (json!({"origin": [0, 0, "h"], "normal": [0, 0, 1]}), true, true),
        (json!({"origin": {"x": 0, "y": 0, "z": 1}, "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), true, true),
        (json!({"x_dir": [1, 0, 0], "y_dir": "y", "normal": [0, 0, 1]}), true, true),
        (json!({"x_dir": [1, 0, 0]}), false, false),
        (json!({"origin": {"x": 0, "y": 0}, "normal": [0, 0, 1]}), false, false),
        (json!({"origin": null, "normal": [0, 0, 1]}), false, false),
        (face(json!({})), false, true),
        (face(json!({"normal": [0, 0, 1]})), true, true),
        (face(json!({"body": "Body1", "index": 0, "path": [1, 2], "fixed": true})), false, true),
        (face(json!({"body": "Body1"})), false, false),
        (face(json!({"index": 0})), false, false),
        (face(json!({"body": "", "index": 0})), false, false),
        (face(json!({"body": "Body1", "index": -1})), false, false),
        (face(json!({"body": "Body1", "index": 1.0})), false, false),
        (face(json!({"path": [0]})), false, false),
        (face(json!({"path": vec![1; 64]})), false, true),
        (face(json!({"path": vec![1; 65]})), false, false),
        (face(json!({"fixed": "yes"})), false, false),
        (json!({"face": "x", "normal": [0, 0, 1]}), true, false),
        (json!({"face": null}), false, false),
    ] {
        assert_eq!(parse::<PlaneParam>(v.clone()).is_some(), as_plane, "{v}");
        assert_eq!(conforms(plane, plane, &v), as_plane, "plane schema {v}");
        let reader = match v.get("face") {
            Some(_) => crate::cmd::face_pick_form(&v).is_ok(),
            None => as_plane,
        };
        assert_eq!(reader, as_base, "reader {v}");
        assert_eq!(parse::<PlaneOrFace>(v.clone()).is_some(), as_base, "{v}");
        assert_eq!(conforms(base, base, &v), as_base, "base schema {v}");
    }
    for v in [json!({"normal": [0, 0, 0]}), json!({"x_dir": [1, 0, 0], "y_dir": [2, 0, 0], "normal": [0, 0, 1]})] {
        assert!(parse::<PlaneParam>(v.clone()).is_none() && conforms(plane, plane, &v), "{v}");
    }
    // An id, an index or a path id written with a fraction (`7.0`) is refused by the readers but
    // is an integer to JSON Schema (`conforms` reads integers as serde does, so it agrees with
    // the readers above; a standard validator would not).
    assert!(parse::<PlaneParam>(json!(7.0)).is_none() && parse::<PlaneOrFace>(face(json!({"path": [1.0]}))).is_none());
}

/// A plane at an angle's `axis` is accepted as `features::axis_line` reads it before it looks
/// anything up, and its schema says the same, apart from what a schema can't say (below).
#[test]
fn axis_lines_match_the_axis_reader() {
    let schema = input_schema_for::<AxisLine>();
    let schema = schema.as_value();
    for (v, accepted) in [
        (json!("X"), true),
        (json!("Bore"), true),
        (json!({"dir": [0, 0, 1]}), true),
        (json!({"origin": [1, 2, 3], "dir": {"x": 0, "y": 1, "z": 0}}), true),
        (json!({"origin": ["1 mm", "r - 2 mm", 0], "dir": [0, 0, 1]}), true),
        (json!({"origin": [true, 0, 0], "dir": [0, 0, 1]}), false),
        (json!({"origin": [0, 0], "dir": [0, 0, 1]}), false),
        (json!({"dir": [0, 0, 1], "type": "world", "axis": "X"}), true),
        (json!({"edge": [1, 2, 3]}), true),
        (json!({"face": [1, 2, 3], "dir": [0, 0, 1]}), true),
        (json!({"face": "x", "dir": [0, 0, 1]}), false),
        (json!({"type": "edge", "at": [1, 2, 3]}), true),
        (json!({"type": "vertex", "at": [1, 2, 3]}), false),
        (json!({"face": "x", "vertex": [1, 2, 3]}), false),
        (json!({"edge": "x", "sketch": 1, "curve": "l1"}), false),
        (json!({}), false),
        (json!(5), false),
        (json!(null), false),
        (json!([0, 0, 1]), false),
    ] {
        assert_eq!(parse::<AxisLine>(v.clone()).is_some(), accepted, "{v}");
        assert_eq!(conforms(schema, schema, &v), accepted, "schema {v}");
    }
    // Where the schema can't follow the reader: a saved edge is read whole by serde, and `dir`
    // must not be zero.
    for v in [json!({"type": "edge", "at": "x"}), json!({"dir": [0, 0, 0]})] {
        assert!(parse::<AxisLine>(v.clone()).is_none() && conforms(schema, schema, &v), "{v}");
    }
}

/// A circular pattern's `axis` accepts every [`AxisLine`] form plus a sketch line reference
/// (`{sketch, curve}` or saved `{type: "sketch_curve", sketch, curve}`) (#33822).
#[test]
fn pattern_axes_match_the_axis_reader() {
    let schema = input_schema_for::<PatternAxis>();
    let schema = schema.as_value();
    for (v, accepted) in [
        (json!("Z"), true),
        (json!({"origin": ["cx", 0, 0], "dir": [0, 0, 1]}), true),
        (json!({"edge": [1, 2, 3]}), true),
        (json!({"face": [1, 2, 3]}), true),
        (json!({"sketch": 1, "curve": "l5"}), true),
        (json!({"sketch": "Guide", "curve": "l5"}), true),
        (json!({"type": "sketch_curve", "sketch": 1, "curve": "l5"}), true),
        (json!({"sketch": 1}), false),
        (json!({"sketch": 1, "point": "p1"}), false),
        (json!({"sketch": 1, "curve": 5}), false),
        (json!({"edge": "x", "sketch": 1, "curve": "l5"}), false),
        (json!({}), false),
    ] {
        assert_eq!(parse::<PatternAxis>(v.clone()).is_some(), accepted, "{v}");
        assert_eq!(conforms(schema, schema, &v), accepted, "schema {v}");
    }
    // Saved sketch_curve is read whole by serde, so bad field types fail deserialize.
    for v in [json!({"type": "sketch_curve", "sketch": "bad", "curve": "l5"}), json!({"type": "sketch_curve"})] {
        assert!(parse::<PatternAxis>(v.clone()).is_none() && conforms(schema, schema, &v), "{v}");
    }
}

/// A revolve's `axis` is accepted as `features::axis_param` reads it before it looks anything up,
/// and its schema says the same, apart from what a schema can't say (below).
#[test]
fn revolve_axes_match_the_axis_reader() {
    let schema = input_schema_for::<RevolveAxis>();
    let schema = schema.as_value();
    for (v, accepted) in [
        (json!("y"), true),
        (json!("Z"), true),
        (json!("z"), true),
        (json!("l1"), true),
        (json!("Spindle"), true),
        (json!(""), true),
        (json!({"dir": [0, 0, 1]}), true),
        (json!({"dir": [0, 0, 0]}), true),
        (json!({"origin": [1, 2, 3], "dir": {"x": 0, "y": 1, "z": 0}}), true),
        (json!({"origin": ["1 mm", 0, {"x": 1}], "dir": [0, 0, 1]}), false),
        (json!({"origin": ["1 mm", "w / 2", 0], "dir": [0, 0, 1]}), true),
        (json!({"origin": {"x": 1, "y": 2, "z": "3 mm"}, "dir": [0, 0, 1]}), true),
        (json!({"origin": "o", "dir": [0, 0, 1]}), false),
        (json!({"origin": null, "dir": [0, 0, 1]}), false),
        (json!({"origin": [1, 2], "dir": [0, 0, 1]}), false),
        (json!({"origin": [0, 0, 0]}), false),
        (json!({"dir": [0, 1]}), false),
        (json!({"dir": "y"}), false),
        (json!({"dir": [0, 0, 1], "type": "sketch_line", "extra": 1}), true),
        // A line of another sketch, named by its owner (#6548), also as saved with its type.
        (json!({"sketch": 12, "curve": "l1"}), true),
        (json!({"sketch": "Axis", "curve": "l1"}), true),
        (json!({"curve": "l1"}), true),
        (json!({"type": "sketch_line", "sketch": 12, "curve": "l1"}), true),
        (json!({"sketch": 12}), false),
        (json!({"sketch": 12, "curve": 5}), false),
        (json!({"type": "sketch_axis", "axis": "x"}), true),
        (json!({"type": "sketch_axis", "axis": "y"}), true),
        (json!({"type": "sketch_axis", "axis": "z"}), false),
        (json!({"type": "sketch_axis", "dir": [0, 0, 1]}), false),
        (json!({"type": "world", "axis": "X"}), true),
        (json!({"type": "world", "axis": "X", "origin": 5, "dir": "q"}), true),
        (json!({"type": "world", "axis": "x"}), false),
        (json!({"type": "world", "axis": 5}), false),
        (json!({"type": "world"}), false),
        (json!({"type": "world", "dir": [0, 0, 1]}), false),
        (json!({"edge": [1, 2, 3]}), true),
        (json!({"face": [1, 2, 3], "dir": [0, 0, 1]}), true),
        (json!({"face": "x", "dir": [0, 0, 1]}), false),
        (json!({"type": "face", "at": [1, 2, 3]}), true),
        (json!({"type": "vertex", "at": [1, 2, 3]}), false),
        (json!({"face": "x", "vertex": [1, 2, 3]}), false),
        (json!({}), false),
        (json!(5), false),
        (json!(true), false),
        (json!(null), false),
        (json!([0, 0, 1]), false),
    ] {
        assert_eq!(parse::<RevolveAxis>(v.clone()).is_some(), accepted, "{v}");
        assert_eq!(conforms(schema, schema, &v), accepted, "schema {v}");
    }
    // Where the schema can't follow the reader: a saved edge is read whole by serde.
    let v = json!({"type": "edge", "at": "x"});
    assert!(parse::<RevolveAxis>(v.clone()).is_none() && conforms(schema, schema, &v), "{v}");
}

/// Revolve's `direction` and `convention` take what the handler reads, and its `to` is a point.
#[test]
fn revolve_keywords_match_the_handler() {
    for (v, accepted) in [
        (json!("symmetric"), true),
        (json!("SYMMETRIC"), true),
        (json!("positive"), true),
        (json!("Positive"), true),
        (json!(" symmetric"), false),
        (json!("negative"), false),
        (json!(true), false),
    ] {
        assert_eq!(parse::<RevolveDirection>(v.clone()).is_some(), accepted, "{v}");
        let schema = input_schema_for::<RevolveDirection>();
        assert_eq!(conforms(schema.as_value(), schema.as_value(), &v), accepted && (v == json!("symmetric") || v == json!("positive")), "schema {v}");
    }
    for (v, accepted) in [
        (json!("sketch_normal"), true),
        (json!("legacy_axis_start"), true),
        (json!("Sketch_Normal"), false),
        (json!("legacy_per_side"), false),
        (json!(null), false),
    ] {
        assert_eq!(parse::<RevolveConventionParam>(v.clone()).is_some(), accepted, "{v}");
    }
    assert!(parse::<RevolveToPoint>(json!([1, 2, 3])).is_some() && parse::<RevolveToPoint>(json!([1, 2])).is_none());
}

/// Revolve's `to` takes a plane and a construction point as `solid.revolve` does (#8527), so a
/// strict check lets them through; anything else is refused with the handler's message.
#[test]
fn revolve_to_takes_a_plane_and_a_construction_point() {
    for v in [json!({"plane": "Stop"}), json!("XZ"), json!({"construct_point": "P1"}), json!([1, 2, 3])] {
        assert!(parse::<RevolveToPoint>(v.clone()).is_some(), "{v}");
    }
    for v in [json!([1, 2]), json!({"edge": [1, 2, 3]}), json!(5)] {
        assert!(parse::<RevolveToPoint>(v.clone()).is_none(), "{v}");
    }
}

/// A construction plane's name is refused when `features::check_plane_name` refuses it. (The
/// schema can't say which names: see `PlaneName`.)
#[test]
fn plane_names_match_check_plane_name() {
    for name in ["Shelf", "XY", " top ", "Front\u{a0}", "RIGHT", "XYZ", "", "前"] {
        let refused = crate::cmd::plane_name_problem(name);
        assert_eq!(parse::<PlaneName>(json!(name)).is_none(), refused.is_some(), "{name:?}");
    }
    assert!(parse::<PlaneName>(json!(5)).is_none());
}

#[test]
fn sketch_edit_contracts_validate_markers_before_changing_the_session() {
    use crate::schema::sketch::{CancelResult, EditParams, EditResult, ExitParams, FinishResult};
    use crate::schema::{ParamCheck, input_schema_for, output_schema_for};
    assert_keys(input_schema_for::<EditParams>(), &["restore_marker", "sketch", "view"]);
    assert_keys(input_schema_for::<ExitParams>(), &["restore_marker"]);
    let mut s = crate::Session::default();
    let run = |s: &mut crate::Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
    let id = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    s.param_check = ParamCheck::Strict;
    let before = s.doc.to_json();
    for marker in [json!(-1), json!(3), json!(1.5), json!(true), json!([])] {
        assert!(s.execute("sketch.edit", &json!({"sketch": id, "restore_marker": marker})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.active_sketch, None);
    }
    for exit in ["sketch.finish", "sketch.cancel"] {
        let r = run(&mut s, "sketch.edit", json!({"sketch": id, "restore_marker": null}));
        let schema = output_schema_for::<EditResult>();
        assert!(conforms(schema.as_value(), schema.as_value(), &r));
        for params in [json!({"restore_marker": "yes"}), json!({"unknown": true})] {
            assert!(s.execute(exit, &params).is_err());
            assert_eq!(s.active_sketch, Some(id));
            assert_eq!(s.doc.marker, Some(1));
        }
        let r = run(&mut s, exit, json!({}));
        let schema = if exit == "sketch.finish" { output_schema_for::<FinishResult>() } else { output_schema_for::<CancelResult>() };
        assert!(conforms(schema.as_value(), schema.as_value(), &r));
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn step_and_component_link_schema_keys_and_replies() {
    use super::{component_link::*, insert_step::InsertStepParams};
    assert_keys(
        input_schema_for::<InsertStepParams>(),
        &[
            "angle",
            "axis",
            "body_index",
            "envelope",
            "flatten",
            "folder",
            "format",
            "history",
            "link",
            "matrix",
            "name",
            "names",
            "options",
            "origin",
            "overwrite",
            "parent",
            "path",
            "pmi",
            "reader",
            "split_folder",
            "split_to_files",
            "structure",
            "tolerance",
            "translate",
            "up",
        ],
    );
    assert_keys(input_schema_for::<UpdateLinksParams>(), &["allow_failing_features", "component", "components", "linked_bodies"]);
    assert_keys(input_schema_for::<BreakLinkParams>(), &["component"]);
    assert_keys(input_schema_for::<LinksParams>(), &[]);
    let examples = [
        (
            "component.links",
            json!({"links": [{"component": 1, "name": "Part", "path": "part.step", "file": "/parts/part.step", "found": true, "changed": false, "structure": false, "flexible": []}]}),
        ),
        (
            "component.links",
            json!({"links": [{"component": 1, "name": "Part", "path": "part.step", "file": "/parts/part.step", "found": false, "changed": null, "structure": false, "flexible": []}]}),
        ),
        (
            "component.links",
            json!({"links": [{"component": 1, "name": "Part", "path": "part.step", "importer": {"format": "step"}, "file": "/parts/part.step", "found": true, "changed": false, "structure": false, "flexible": []}]}),
        ),
        (
            "component.links",
            json!({"links": [{"component": 2, "name": "Board", "path": "board.kic", "importer": {"format": "kic.convert", "plugin": "kic", "version": "1.2"}, "file": "/parts/board.kic", "found": true, "changed": true, "structure": false, "flexible": []}]}),
        ),
        (
            "component.links",
            json!({"links": [{"component": 1, "name": "Part", "path": "part.step", "file": "/parts/part.step", "found": null, "host": "nas", "state": "not_allowed", "reason": "not allowed"}]}),
        ),
        (
            "component.update_links",
            json!({"updated": ["Part"], "unchanged": [], "failed": [{"component": 2, "name": "Missing", "error": "file missing"}], "warnings": ["Missing keeps its bodies"]}),
        ),
        (
            "component.break_link",
            json!({"component": 1, "path": "part.step", "history": false, "features": [], "components": 0, "parameters": [], "renamed_parameters": [], "nested_links": [], "notices": ["Part has no history"], "warnings": []}),
        ),
        (
            "component.break_link",
            json!({"component": 1, "path": "plate.sc", "history": true, "features": ["Box1"], "components": 0, "parameters": ["w_2"], "renamed_parameters": [{"from": "w", "to": "w_2"}], "nested_links": [], "notices": [], "warnings": []}),
        ),
        ("component.links", json!({"links": [], "param_warnings": ["unknown parameter"]})),
        (
            "file.insert_step",
            json!({"path": "part.step", "feature": 1, "name": "Import", "component": 1, "component_name": "Part", "occurrence": 1, "bodies": ["Box"], "created_bodies": ["Box"], "warnings": [], "system": "SolidCraft", "content_sha256": "0000000000000000000000000000000000000000000000000000000000000000"}),
        ),
    ];
    for (id, reply) in examples {
        let spec = crate::find_command(id).unwrap();
        let schema = spec.output.unwrap()();
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{id}: {reply}");
    }
    let mut s = crate::Session { param_check: ParamCheck::Strict, ..Default::default() };
    for (id, params) in [
        ("file.insert_step", json!({"path": "part.step", "link": "yes"})),
        ("file.insert_step", json!({"path": "part.step", "unknown": true})),
        ("component.update_links", json!({"components": "all"})),
        ("component.update_links", json!({"component": null})),
        ("component.update_links", json!({"components": null})),
        ("component.break_link", json!({"component": []})),
        ("component.links", json!({"unknown": true})),
    ] {
        let before = s.doc.to_json();
        assert!(s.execute(id, &params).is_err(), "{id} {params}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn precompile_schema_keys() {
    use crate::schema::plugin::{PrecompileParams, PrecompileResult};
    assert_keys(crate::schema::input_schema_for::<PrecompileParams>(), &["plugin"]);
    // A reply schema lists its own fields (plus the shared ones every reply carries) and is not
    // closed the way an input is, so check that each field of the result is declared.
    let output = crate::schema::output_schema_for::<PrecompileResult>();
    let keys = schema_keys(output.as_value());
    for field in ["cached", "plugin", "seconds", "version"] {
        assert!(keys.contains(field), "{field} missing from {keys:?}");
    }
}

// #23215: how commands read lengths and points today. Nothing here changes behaviour: the list
// and the table record it, so that the units rule planned for a versioned interface changes it
// on purpose, field by field, with a reviewed reason for each changed line.

/// The schema types that carry a length or a point.
const LENGTH_TYPES: [&str; 7] = ["LengthExpr", "PointExpr2", "PointExpr3", "Point2", "Point3", "Move2", "Move3"];

/// Every property under `node`, with its path from the command's top level: `.key`, `<Def>` for a
/// shared definition entered through `$ref`, `[]` for an item. `inside` holds the definitions
/// already entered on the way down, so a definition that contains itself stops there, while two
/// fields of the same type are both walked.
fn walk_schema(node: &Value, root: &Value, path: &str, inside: &mut BTreeSet<String>, visit: &mut dyn FnMut(&str, &Value)) {
    if let Some(r) = node.get("$ref").and_then(Value::as_str) {
        let name = r.rsplit('/').next().unwrap_or(r);
        visit(path, node);
        if !inside.contains(name)
            && let Some(def) = root.get("$defs").and_then(|d| d.get(name))
        {
            inside.insert(name.to_string());
            walk_schema(def, root, &format!("{path}<{name}>"), inside, visit);
            inside.remove(name);
        }
    }
    for (key, property) in node.get("properties").and_then(Value::as_object).into_iter().flatten() {
        walk_schema(property, root, &format!("{path}.{key}"), inside, visit);
    }
    for key in ["anyOf", "oneOf", "allOf", "prefixItems"] {
        for item in node.get(key).and_then(Value::as_array).into_iter().flatten() {
            walk_schema(item, root, path, inside, visit);
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(item) = node.get(key).filter(|v| v.is_object()) {
            walk_schema(item, root, &format!("{path}[]"), inside, visit);
        }
    }
}

/// `command path Type` for every length or point field of every command's contract, sorted.
fn length_fields() -> Vec<String> {
    let mut lines = BTreeSet::new();
    for spec in crate::cmd::command_specs() {
        let Some(c) = spec.contract else { continue };
        let schema = c.input_schema();
        let root = schema.as_value();
        let mut seen = BTreeSet::new();
        walk_schema(root, root, "", &mut seen, &mut |path, node| {
            let name = node.get("$ref").and_then(Value::as_str).and_then(|r| r.rsplit('/').next()).unwrap_or("");
            if LENGTH_TYPES.contains(&name) {
                lines.insert(format!("{} {} {name}", spec.id, if path.is_empty() { "." } else { path }));
            }
        });
    }
    lines.into_iter().collect()
}

const LENGTH_FIELDS: &str = include_str!("../../../../tests/units/length_fields.txt");

/// Every length and point field any command takes is listed in `tests/units/length_fields.txt`,
/// with its schema type, so that a new one (or a changed type) shows in review and the units rule
/// (#23215) has the whole list to decide on. `LENGTH_FIELDS_BLESS=1 cargo test -p solidcraft-engine
/// every_length_and_point_field_is_listed` rewrites the list.
#[test]
fn every_length_and_point_field_is_listed() {
    let now = length_fields();
    let listed: Vec<&str> = LENGTH_FIELDS.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    if std::env::var_os("LENGTH_FIELDS_BLESS").is_some() {
        let header = LENGTH_FIELDS.lines().take_while(|l| l.starts_with('#')).collect::<Vec<_>>().join("\n");
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/units/length_fields.txt");
        std::fs::write(path, format!("{header}\n{}\n", now.join("\n"))).unwrap();
        return;
    }
    let listed_set: BTreeSet<&str> = listed.iter().copied().collect();
    let now_set: BTreeSet<&str> = now.iter().map(String::as_str).collect();
    let added: Vec<&&str> = now_set.difference(&listed_set).take(20).collect();
    let gone: Vec<&&str> = listed_set.difference(&now_set).take(20).collect();
    assert!(
        added.is_empty() && gone.is_empty(),
        "tests/units/length_fields.txt is out of date (LENGTH_FIELDS_BLESS=1 rewrites it)\nnew: {added:#?}\ngone: {gone:#?}"
    );
    assert!(now.len() > 1000, "only {} length and point fields were found", now.len());
}

// How each length and point field reads a bare value today (#23215), recorded per field.
//
// `tests/units/recipes/<command>.json` holds one recipe per field: the setup a valid call needs, the
// call with `"$V"` where the value goes, and one number to read back that grows with the length (a
// box size or position, or a number from a reply). A reply is read with a dotted `path` (`reply`, or
// `query` and `path`): object keys and list indexes, or `[key=value]` for the first list element
// whose `key` is `value`, such as `faces.[surface_type=cylinder].cylinder.radius` where a boolean's
// face order can shift with the value. Each recipe runs in an inch design with the value
// written three ways: `"v in"`, the JSON number `v` and the text `"v"`. What each run read (or that it
// was refused) is recorded next to the recipe, with the rule it shows: `design` (a bare value is in
// the design's unit), `mm`, `refused`, or, for fields that take no unit (picks), `taken`/`refused`,
// and `rejected` where every form is refused. A recipe that can't be measured this way (the runs
// with units don't move the reading, or it isn't linear) is recorded as `skip`, with the reason, and
// the check says when that changes.
//
// A change in what a field reads is a change in what scripts build: it belongs to the versioned units
// rule, with a reason. `UNITS_RECIPES_BLESS=1 cargo test -p solidcraft-engine units_recipes` runs every
// recipe again (with `"2v in"` and `"3v in"` as well, to work out the rule) and rewrites the records.

/// Shards, so the test runner spreads the recipes over its threads.
const RECIPE_SHARDS: usize = 16;

fn recipes_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/units/recipes")
}

/// Every recipe file, as (command, path), sorted by command.
fn recipe_files() -> Vec<(String, std::path::PathBuf)> {
    let mut files: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(recipes_dir())
        .unwrap()
        .filter_map(|e| {
            let path = e.ok()?.path();
            let command = path.file_name()?.to_str()?.strip_suffix(".json")?.to_string();
            Some((command, path))
        })
        .collect();
    files.sort();
    files
}

fn read_recipes(path: &std::path::Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path).unwrap();
    match serde_json::from_str(&text).unwrap() {
        Value::Array(a) => a,
        other => panic!("{}: a recipe file is a list, not {other}", path.display()),
    }
}

/// The files of one shard: each file goes whole to the shard with the fewest recipes so far, so a
/// rewrite touches each file from one shard only.
fn shard_files(shard: usize) -> Vec<(String, std::path::PathBuf)> {
    let mut files: Vec<(usize, String, std::path::PathBuf)> = recipe_files().into_iter().map(|(c, p)| (read_recipes(&p).len(), c, p)).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut load = [0usize; RECIPE_SHARDS];
    let mut mine = Vec::new();
    for (n, command, path) in files {
        let k = (0..RECIPE_SHARDS).min_by_key(|&k| (load[k], k)).unwrap_or(0);
        load[k] += n;
        if k == shard {
            mine.push((command, path));
        }
    }
    mine
}

/// One run of a recipe: the number it read, or the call was refused, or something else failed (the
/// setup, the steps after the call, or the reading).
#[derive(Clone, Debug)]
enum Run {
    Read(f64),
    Refused(String),
    Broken(String),
}

fn fill(node: &Value, v: &Value) -> Value {
    match node {
        Value::String(s) if s == "$V" => v.clone(),
        Value::String(s) if s == "$-V" => match v {
            Value::Number(n) => Value::from(-n.as_f64().unwrap_or(f64::NAN)),
            Value::String(t) => Value::String(t.strip_prefix('-').map_or_else(|| format!("-{t}"), str::to_string)),
            other => other.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, v)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), fill(x, v))).collect()),
        other => other.clone(),
    }
}

/// Follows a dotted path into a reply: a key of an object, an index into a list, or, in a list,
/// `[key=value]` for the first element whose `key` is `value` (a string, a number or a bool; dots
/// inside the brackets belong to the value), so a recipe can read "the first cylinder face" where
/// the face order may move.
fn dig<'a>(mut v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut parts = Vec::new();
    let (mut start, mut depth) = (0, 0usize);
    for (i, c) in path.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '.' if depth == 0 => {
                parts.push(&path[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&path[start..]);
    let is = |got: &Value, want: &str| match got {
        Value::String(s) => s == want,
        Value::Number(n) => want.parse::<f64>().is_ok_and(|w| n.as_f64() == Some(w)),
        Value::Bool(b) => want.parse::<bool>() == Ok(*b),
        _ => false,
    };
    for part in parts.into_iter().filter(|p| !p.is_empty()) {
        v = match v {
            Value::Array(a) => match part.strip_prefix('[').and_then(|p| p.strip_suffix(']')).and_then(|p| p.split_once('=')) {
                Some((key, want)) => a.iter().find(|x| x.get(key).is_some_and(|got| is(got, want)))?,
                None => a.get(part.parse::<usize>().ok()?)?,
            },
            Value::Object(o) => o.get(part)?,
            _ => return None,
        };
    }
    Some(v)
}

fn steps<'a>(recipe: &'a Value, key: &str) -> &'a [Value] {
    recipe.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// Runs a recipe in a fresh inch design with `value` in place of `"$V"`.
fn run_recipe(recipe: &Value, value: &Value) -> Run {
    let go = || -> Run {
        let mut s = Session::default();
        if let Err(e) = s.execute("document.units", &json!({"units": "in"})) {
            return Run::Broken(format!("document.units: {e}"));
        }
        let step = |s: &mut Session, what: &str, i: usize, step: &Value, value: Option<&Value>| -> Result<Value, String> {
            let id = step["command"].as_str().unwrap_or("");
            let params = step.get("params").cloned().unwrap_or(json!({}));
            let params = value.map_or(params.clone(), |v| fill(&params, v));
            s.execute(id, &params).map_err(|e| format!("{what} step {} ({id}): {e}", i + 1))
        };
        for (i, st) in steps(recipe, "setup").iter().enumerate() {
            if let Err(e) = step(&mut s, "setup", i, st, None) {
                return Run::Broken(e);
            }
        }
        let reply = match step(&mut s, "call", 0, &recipe["call"], Some(value)) {
            Ok(r) => r,
            Err(e) => return Run::Refused(e),
        };
        for (i, st) in steps(recipe, "after").iter().enumerate() {
            if let Err(e) = step(&mut s, "after", i, st, None) {
                return Run::Broken(e);
            }
        }
        let read = &recipe["read"];
        let x = if let Some(path) = read.get("reply").and_then(Value::as_str) {
            dig(&reply, path).and_then(Value::as_f64)
        } else if let Some(query) = read.get("query") {
            match step(&mut s, "query", 0, query, None) {
                Ok(r) => dig(&r, read["path"].as_str().unwrap_or("")).and_then(Value::as_f64),
                Err(e) => return Run::Broken(e),
            }
        } else {
            let m = match s.execute("inspect.measure", &json!({})) {
                Ok(m) => m,
                Err(e) => return Run::Broken(format!("inspect.measure: {e}")),
            };
            let axis = ["x", "y", "z"].iter().position(|a| read["bbox"].as_str() == Some(*a)).unwrap_or(0);
            let bodies = m["bodies"].as_array().map_or(&[][..], Vec::as_slice);
            let lo = bodies.iter().filter_map(|b| b["bbox"]["min"][axis].as_f64()).fold(f64::INFINITY, f64::min);
            let hi = bodies.iter().filter_map(|b| b["bbox"]["max"][axis].as_f64()).fold(f64::NEG_INFINITY, f64::max);
            let x = match read["stat"].as_str().unwrap_or("size") {
                "center" => (hi + lo) / 2.0,
                "min" => lo,
                "max" => hi,
                _ => hi - lo,
            };
            x.is_finite().then_some(x)
        };
        x.map_or_else(|| Run::Broken(format!("nothing to read with {read}")), Run::Read)
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(go)).unwrap_or_else(|_| Run::Broken("panicked".into()))
}

fn recipe_value(recipe: &Value) -> f64 {
    recipe["value"].as_f64().unwrap_or(f64::NAN)
}

/// The value written with its unit: `"<k·v> in"`.
fn inches(recipe: &Value, k: f64) -> Value {
    let v = &recipe["value"];
    let text = if k == 1.0 { v.to_string() } else { (k * recipe_value(recipe)).to_string() };
    Value::String(format!("{text} in"))
}

/// The three forms the check runs, by name.
fn forms(recipe: &Value) -> [(&'static str, Value); 3] {
    let v = recipe["value"].clone();
    [("unit", inches(recipe, 1.0)), ("number", v.clone()), ("text", Value::String(v.to_string()))]
}

fn recorded_run(r: &Run) -> Value {
    match r {
        Run::Read(x) => Value::from((x * 1e6).round() / 1e6),
        Run::Refused(_) => Value::from("refused"),
        Run::Broken(e) => Value::from(format!("broken: {e}")),
    }
}

fn same_reading(got: &Run, want: &Value) -> bool {
    match (got, want) {
        (Run::Read(x), Value::Number(w)) => w.as_f64().is_some_and(|w| (x - w).abs() <= 1e-5 * w.abs().max(1.0)),
        (Run::Refused(_), Value::String(w)) => w == "refused",
        (Run::Broken(_), Value::String(w)) => w.starts_with("broken"),
        _ => false,
    }
}

/// Works out the rule a recipe shows and what it reads, as written next to it.
fn bless_recipe(recipe: &Value) -> Value {
    let v = recipe_value(recipe);
    let [unit, number, text] = forms(recipe).map(|(_, f)| run_recipe(recipe, &f));
    let reads = json!({"unit": recorded_run(&unit), "number": recorded_run(&number), "text": recorded_run(&text)});
    let unit_read = reads["unit"].clone();
    let skip = |why: String| json!({ "skip": why, "unit": unit_read });
    if let Run::Refused(e) = &unit {
        if !matches!(run_recipe(recipe, &inches(recipe, 2.0)), Run::Refused(_)) {
            return skip(format!("only one of the runs with units was refused: {e}"));
        }
        let label = |r: &Run| match r {
            Run::Read(_) => Some("taken"),
            Run::Refused(_) => Some("refused"),
            Run::Broken(_) => None,
        };
        return match (label(&number), label(&text)) {
            (Some("refused"), Some("refused")) => json!({"number": "rejected", "text": "rejected", "reads": reads, "why": e}),
            (Some(n), Some(t)) => json!({"number": n, "text": t, "units": "takes no units", "reads": reads, "why": e}),
            _ => skip(format!("a bare run failed: {reads}")),
        };
    }
    let (Run::Read(u1), Run::Read(u2), Run::Read(u3)) =
        (unit.clone(), run_recipe(recipe, &inches(recipe, 2.0)), run_recipe(recipe, &inches(recipe, 3.0)))
    else {
        return skip(format!("a run with units failed: {}", recorded_run(&unit)));
    };
    if (u2 - u1).abs() < 1e-9 {
        return skip(format!("the reading doesn't change with the value ({u1})"));
    }
    // reading = a + b × length in mm, through (25.4 v, u1) and (50.8 v, u2)
    let b = (u2 - u1) / (25.4 * v);
    let a = u1 - b * 25.4 * v;
    let as_mm = |r: f64| (r - a) / b;
    if (as_mm(u3) - 76.2 * v).abs() > 1e-4 * (76.2 * v).max(1.0) {
        return skip(format!("the reading isn't linear in the length (3v in reads as {} mm)", as_mm(u3)));
    }
    let rule = |r: &Run| -> Option<String> {
        match r {
            Run::Refused(_) => Some("refused".into()),
            Run::Broken(_) => None,
            Run::Read(x) => {
                let mm = as_mm(*x);
                let tol = 1e-4 * (25.4 * v).abs().max(1.0);
                Some(if (mm - 25.4 * v).abs() <= tol {
                    "design".into()
                } else if (mm - v).abs() <= tol {
                    "mm".into()
                } else {
                    format!("unclear ({mm:.6} mm)")
                })
            }
        }
    };
    match (rule(&number), rule(&text)) {
        (Some(n), Some(t)) => json!({"number": n, "text": t, "reads": reads}),
        _ => skip(format!("a bare run failed: {reads}")),
    }
}

/// Runs one shard's recipes and checks each reads what is recorded (or, blessing, records it).
fn check_recipe_shard(shard: usize) {
    let bless = std::env::var_os("UNITS_RECIPES_BLESS").is_some();
    let mut wrong = Vec::new();
    for (command, path) in shard_files(shard) {
        let mut recipes = read_recipes(&path);
        for recipe in &mut recipes {
            let field = recipe["field"].as_str().unwrap_or("?").to_string();
            if bless {
                let recorded = bless_recipe(recipe);
                if let Some(o) = recipe.as_object_mut() {
                    o.insert("recorded".into(), recorded);
                }
                continue;
            }
            let recorded = &recipe["recorded"];
            if recorded.get("skip").is_some() {
                // Not measurable this way today (often a bug of its own): one run with its unit says
                // when a change moves the reading, so the record catches up.
                let got = run_recipe(recipe, &inches(recipe, 1.0));
                if !same_reading(&got, &recorded["unit"]) {
                    let (want, now) = (&recorded["unit"], recorded_run(&got));
                    wrong.push(format!("{command} {field}: recorded as not measurable ({want} with its unit), now {now}"));
                }
                continue;
            }
            for (name, form) in forms(recipe) {
                let got = run_recipe(recipe, &form);
                let want = &recorded["reads"][name];
                if !same_reading(&got, want) {
                    let rule = format!("number {}, text {}", recorded["number"], recorded["text"]);
                    wrong.push(format!("{command} {field}: {name} {form} recorded {want} ({rule}), now {}", recorded_run(&got)));
                }
            }
        }
        if bless {
            // Write beside the file and rename over it, so another shard reading the
            // recipes meanwhile sees the old file or the new one, never half of one. The
            // process id keeps two blessing runs from sharing a staging file, and
            // `recipe_files` skips the `.json.<pid>.tmp` name.
            let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
            std::fs::write(&tmp, format!("{}\n", serde_json::to_string_pretty(&recipes).unwrap())).unwrap();
            std::fs::rename(&tmp, &path).unwrap();
        }
    }
    assert!(
        wrong.is_empty(),
        "a field reads a value differently than recorded in tests/units/recipes (#23215): a change in what \
         scripts build belongs to the versioned units rule; if it is meant, UNITS_RECIPES_BLESS=1 records it\n{}",
        wrong.join("\n")
    );
}

macro_rules! recipe_shards {
    ($($name:ident = $k:expr),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                check_recipe_shard($k);
            }
        )*
    };
}

recipe_shards!(
    units_recipes_00 = 0,
    units_recipes_01 = 1,
    units_recipes_02 = 2,
    units_recipes_03 = 3,
    units_recipes_04 = 4,
    units_recipes_05 = 5,
    units_recipes_06 = 6,
    units_recipes_07 = 7,
    units_recipes_08 = 8,
    units_recipes_09 = 9,
    units_recipes_10 = 10,
    units_recipes_11 = 11,
    units_recipes_12 = 12,
    units_recipes_13 = 13,
    units_recipes_14 = 14,
    units_recipes_15 = 15,
);

/// A recipe's read path takes keys, indexes and `[key=value]` (the first list element whose `key` is
/// `value`, a string, number or bool, dots and all), and finds nothing where nothing matches.
#[test]
fn units_recipe_paths_pick_by_index_or_field() {
    let reply = json!({"faces": [
        {"surface_type": "plane", "area": 1.0},
        {"surface_type": "cylinder", "cylinder": {"radius": 2.0}, "index": 1},
        {"surface_type": "cylinder", "cylinder": {"radius": 3.0}, "index": 2, "name": "F1.face.2"},
        {"surface_type": "torus", "radius": 2.5, "area": 7.0, "exact": true},
    ]});
    assert_eq!(dig(&reply, "faces.0.area"), Some(&json!(1.0)));
    assert_eq!(dig(&reply, "faces.[surface_type=cylinder].cylinder.radius"), Some(&json!(2.0)));
    assert_eq!(dig(&reply, "faces.[index=2].cylinder.radius"), Some(&json!(3.0)));
    assert_eq!(dig(&reply, "faces.[radius=2.5].area"), Some(&json!(7.0)));
    assert_eq!(dig(&reply, "faces.[name=F1.face.2].index"), Some(&json!(2)));
    assert_eq!(dig(&reply, "faces.[exact=true].radius"), Some(&json!(2.5)));
    assert_eq!(dig(&reply, "faces.[surface_type=sphere].area"), None);
    assert_eq!(dig(&reply, "faces.[surface_type].area"), None);
}

/// Every recipe names a command that exists and a field `tests/units/length_fields.txt` lists for
/// it, and has been recorded.
#[test]
fn units_recipes_name_listed_fields() {
    let listed: BTreeSet<(&str, &str)> = LENGTH_FIELDS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?, w.next()?))
        })
        .collect();
    let mut bad = Vec::new();
    let mut covered = BTreeSet::new();
    for (command, path) in recipe_files() {
        for recipe in read_recipes(&path) {
            let field = recipe["field"].as_str().unwrap_or("");
            if !listed.contains(&(command.as_str(), field)) {
                bad.push(format!("{command} {field}: not in length_fields.txt"));
            }
            if recipe.get("recorded").is_none() {
                bad.push(format!("{command} {field}: not recorded yet (UNITS_RECIPES_BLESS=1)"));
            }
            covered.insert((command.clone(), field.to_string()));
        }
    }
    assert!(bad.is_empty(), "tests/units/recipes:\n{}", bad.join("\n"));
    assert!(covered.len() > 400, "only {} fields have a recipe", covered.len());
}

/// A handler's raw serde refusal is put in the contract's words about the key it names: the
/// missing key the handler stops at, though the contract lists a stray key first; and from a key
/// name cut at 64 bytes (two keys can share the cut text) no value is read.
#[test]
fn a_raw_serde_refusal_names_the_missing_key_and_reads_no_value_from_a_cut_key_name() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Tolerant {
        #[allow(dead_code)]
        mode: String,
    }
    let contract = check::TypedContract::<Tolerant>::new();
    let said = check::reword_raw_serde(Some(&contract), &json!({"zzz": 1}), "missing field `mode`".to_string());
    assert_eq!(said, "`mode` is required");
    let mut p = serde_json::Map::new();
    p.insert("a".repeat(70), json!(1));
    p.insert(format!("{}…", "a".repeat(64)), json!(2));
    let said = check::reword_raw_serde(Some(&contract), &Value::Object(p), "invalid type: integer `-1`, expected usize".to_string());
    assert!(!said.contains("(got 2)") && !said.contains("(got 1)"), "a value was read from a cut key name: {said}");
}
