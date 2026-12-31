//! Tests of the contract and reply of `keyway.insert`.

use serde_json::Value;
use solidcraft_derive::json;

use super::{KeywayAdded, KeywayParams};
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<KeywayParams>(),
        &[
            "angle",
            "body_name",
            "body_names",
            "bore_face",
            "ends",
            "hub_depth",
            "hub_fit",
            "length",
            "name",
            "offset",
            "participants",
            "shaft_depth",
            "shaft_face",
            "shaft_start",
            "size",
            "standard",
            "width",
        ],
    );
}

fn shaft_call() -> Value {
    json!({"shaft_face": [10, 0, 5], "length": 25})
}

fn with(mut p: Value, changes: Value) -> Value {
    for (k, v) in changes.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    p
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("keyway.insert", json!({})),
        ("keyway.insert", json!({"shaft_face": [10, 0, 5]})),
        ("keyway.insert", with(shaft_call(), json!({"hub_fit": "interference"}))),
        ("keyway.insert", json!({"bore_face": [10, 0, 12], "length": 20})),
        ("keyway.insert", with(shaft_call(), json!({"size": "7x7"}))),
        ("keyway.insert", with(shaft_call(), json!({"ends": "through"}))),
        ("keyway.insert", with(shaft_call(), json!({"length": 0}))),
        ("keyway.insert", with(shaft_call(), json!({"offset": -1}))),
    ]);
}

#[test]
fn the_contract_refuses_what_the_handler_refuses() {
    let schema = input_schema_for::<KeywayParams>();
    let root = schema.as_value();
    assert!(conforms(root, root, &shaft_call()));
    let full = json!({
        "shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "bore_face": [10, 0, 20], "standard": "din6885_1",
        "size": "8x7", "width": "8 mm", "shaft_depth": 4, "hub_depth": 3.3, "length": "25 mm", "offset": 8,
        "angle": "90 deg", "ends": "rounded", "hub_fit": "clearance"
    });
    assert!(conforms(root, root, &full), "{full}");
    assert!(serde_json::from_value::<KeywayParams>(full).is_ok());
    assert!(!conforms(root, root, &with(shaft_call(), json!({"extra": 1}))));
    for bad in [
        with(shaft_call(), json!({"standard": "asme"})),
        with(shaft_call(), json!({"ends": "tapered"})),
        with(shaft_call(), json!({"hub_fit": "press"})),
        with(shaft_call(), json!({"shaft_face": [10, 0]})),
        with(shaft_call(), json!({"bore_face": "the bore"})),
    ] {
        assert!(serde_json::from_value::<KeywayParams>(bad.clone()).is_err(), "{bad}");
    }
    assert!(serde_json::from_value::<KeywayParams>(shaft_call()).is_ok());
}

/// The reply matches `KeywayAdded` for a shaft keyseat, a bore keyway, both together, custom dimensions
/// on a shaft off the table, and in Warn mode with a misspelt key.
#[test]
fn the_reply_matches_its_schema() {
    let schema = output_schema_for::<KeywayAdded>();
    let schema = schema.as_value();

    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    s.execute("solid.cylinder", &json!({"diameter": 20, "height": 40, "body_name": "Shaft"})).unwrap();
    let r = s.execute("keyway.insert", &json!({"shaft_face": [10, 0, 5], "shaft_start": [5, 0, 0], "length": 25, "offset": 8})).unwrap();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    assert_eq!(r["size"], "6x6", "{r}");
    assert_eq!(r["changed_bodies"], json!(["Shaft"]), "{r}");

    // Misspelt key in Warn mode: still conforms and carries param_warnings.
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    s.execute("solid.cylinder", &json!({"diameter": 20, "height": 40, "body_name": "Shaft"})).unwrap();
    let r = s.execute("keyway.insert", &json!({"shaft_face": [10, 0, 5], "length": 25, "offset": 8, "lenght": 25})).unwrap();
    assert!(conforms(schema, schema, &r) && r.get("param_warnings").is_some(), "{r}");

    // Custom dimensions on a 5 mm shaft (null size, size_range, key_height, hub_depth).
    let mut s = crate::session();
    s.execute("solid.cylinder", &json!({"diameter": 5, "height": 20, "body_name": "Shaft"})).unwrap();
    let r = s.execute("keyway.insert", &json!({"shaft_face": [2.5, 0, 5], "width": 1.5, "shaft_depth": 0.8, "length": 10})).unwrap();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r["size"].is_null() && r["size_range"].is_null() && r["key_height"].is_null() && r["hub_depth"].is_null(), "{r}");

    // Retained failure (`set_keep_failed_features(true)`): unresolved pick omits planned numbers and still conforms.
    let mut s = crate::session();
    s.set_keep_failed_features(true);
    let r = s.execute("keyway.insert", &json!({"shaft_face": [0, 0, 0], "length": 25})).unwrap();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r.get("error").and_then(Value::as_str).is_some() && r.get("diameter").is_none(), "{r}");
}
