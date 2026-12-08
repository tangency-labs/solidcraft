use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_derive::json;

use super::{ViewPickParams, ViewPickResult};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

/// One ray straight down at the origin.
fn ray() -> Value {
    json!({"origin": [0, 0, 50], "dir": [0, 0, -1]})
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<ViewPickParams>(),
        &[
            "all",
            "bodies",
            "cloud_radius",
            "clouds",
            "edge_px",
            "edges",
            "frame",
            "height",
            "include_ghosted",
            "pixels",
            "point_px",
            "rays",
            "sketch",
            "width",
        ],
    );
}

/// #24499: calls with `bodies` that fail today get the same message in strict: `string_list`'s
/// for `bodies` of the wrong shape (`NameList` gives them), the handler's own for a body the
/// design lacks.
#[test]
fn strict_keeps_todays_errors() {
    let too_many = vec![json!("A"); 10_001];
    assert_strict_keeps_todays_errors(&[
        ("view.pick", json!({"rays": [ray()], "bodies": 5})),
        ("view.pick", json!({"rays": [ray()], "bodies": {"name": "A"}})),
        ("view.pick", json!({"rays": [ray()], "bodies": ["A", 1]})),
        ("view.pick", json!({"rays": [ray()], "bodies": too_many})),
        ("view.pick", json!({"rays": [ray()], "bodies": ["Nope"]})),
        ("view.pick", json!({"rays": [ray()], "bodies": "Nope"})),
    ]);
}

/// #24499: the contract takes what the input schema allows: each call's check finds no issue
/// exactly when it matches the schema.
#[test]
fn the_check_takes_what_the_schema_allows() {
    let schema = input_schema_for::<ViewPickParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({"rays": [ray()]}), true),
        (json!({"rays": [ray()], "bodies": "Box"}), true),
        (json!({"rays": [ray()], "bodies": ["Box", "Other"]}), true),
        (json!({"rays": [ray()], "bodies": []}), true),
        (json!({"rays": [ray()], "bodies": null}), true),
        (json!({"rays": [ray()], "bodies": ["Box"], "all": true}), true),
        (json!({"rays": [ray()], "bodies": 5}), false),
        (json!({"rays": [ray()], "bodies": ["Box", 1]}), false),
        (json!({"rays": [ray()], "bodies": {"name": "Box"}}), false),
        (json!({"rays": [ray()], "body": "Box"}), false),
    ] {
        let issues = crate::schema::issues("view.pick", &p);
        assert_eq!(issues.is_empty(), takes, "{p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// The keys of an object.
fn keys(v: &Value) -> BTreeSet<&str> {
    v.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect()
}

/// #24499: `view.pick` replies as its output schema says, in Warn without warnings, with and
/// without `bodies` and `all`: a hit, a miss, the body named and one left out.
#[test]
fn view_pick_replies_with_its_schema() {
    let mut s = Session::default();
    for p in [
        json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 0], "operation": "new", "body_name": "Box"}),
        json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, -30], "operation": "new", "body_name": "Below"}),
    ] {
        s.execute("solid.box", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    }
    s.param_check = ParamCheck::Warn;
    let schema = output_schema_for::<ViewPickResult>();
    let schema = schema.as_value();
    let miss = json!({"origin": [100, 100, 50], "dir": [0, 0, -1]});
    for p in [
        json!({"rays": [ray(), miss]}),
        json!({"rays": [ray(), miss], "bodies": ["Below"]}),
        json!({"rays": [ray(), miss], "bodies": "Box", "all": true}),
        json!({"rays": [ray()], "bodies": [], "all": true}),
        json!({"rays": [ray()], "bodies": null}),
    ] {
        let r = s.execute("view.pick", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{p}: {r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        assert_eq!(keys(&r), BTreeSet::from(["frame", "hits"]), "{p}: {r}");
    }
    let r = s.execute("view.pick", &json!({"rays": [ray()], "bodies": ["Below"]})).unwrap_or_default();
    assert_eq!(r["hits"][0]["body"], "Below", "{r}");
    assert!((r["hits"][0]["depth"].as_f64().unwrap_or(f64::NAN) - 70.0).abs() < 1e-9, "{r}");
}
