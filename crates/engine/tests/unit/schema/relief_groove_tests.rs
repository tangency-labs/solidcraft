//! Tests of the contract and reply of `relief_groove.insert`.

use serde_json::Value;
use solidcraft_derive::json;

use super::{ReliefGrooveAdded, ReliefGrooveParams};
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<ReliefGrooveParams>(),
        &[
            "body",
            "body_name",
            "body_names",
            "depth",
            "designation",
            "edge",
            "face_depth",
            "form",
            "load",
            "name",
            "participants",
            "radius",
            "size",
            "standard",
            "width",
        ],
    );
}

fn edge_call() -> Value {
    json!({"edge": [15, 0, 40]})
}

fn with(mut p: Value, changes: Value) -> Value {
    for (k, v) in changes.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    p
}

/// Calls that fail today give the same message in strict; a missing `edge` is checked by
/// `the_contract_refuses_what_the_handler_refuses` (strict formats missing fields as `` `edge` is required ``).
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("relief_groove.insert", edge_call()),
        ("relief_groove.insert", with(edge_call(), json!({"form": "F", "size": "0.6x0.3"}))),
        ("relief_groove.insert", with(edge_call(), json!({"size": "7x7"}))),
        ("relief_groove.insert", with(edge_call(), json!({"form": "G", "width": 2}))),
        ("relief_groove.insert", with(edge_call(), json!({"radius": 0}))),
        ("relief_groove.insert", with(edge_call(), json!({"depth": -1}))),
    ]);
}

#[test]
fn the_contract_refuses_what_the_handler_refuses() {
    let schema = input_schema_for::<ReliefGrooveParams>();
    let root = schema.as_value();
    assert!(conforms(root, root, &edge_call()));
    let full = json!({
        "edge": [15, 0, 40], "body": "Shaft", "form": "F", "load": "fatigue", "standard": "iso_18388_2016",
        "designation": "iso_18388", "size": "F 1.2 x 0.2", "radius": "1.2 mm", "depth": 0.2, "width": "2.5",
        "face_depth": 0.1, "name": "Groove"
    });
    assert!(conforms(root, root, &full), "{full}");
    assert!(serde_json::from_value::<ReliefGrooveParams>(full).is_ok());
    assert!(!conforms(root, root, &with(edge_call(), json!({"extra": 1}))));
    for bad in [
        json!({}),
        with(edge_call(), json!({"form": "K"})),
        with(edge_call(), json!({"load": "heavy"})),
        with(edge_call(), json!({"standard": "din_509_2006"})),
        with(edge_call(), json!({"designation": "din509"})),
        with(edge_call(), json!({"edge": [15, 0]})),
        with(edge_call(), json!({"edge": "the shoulder"})),
    ] {
        assert!(serde_json::from_value::<ReliefGrooveParams>(bad.clone()).is_err(), "{bad}");
    }
    assert!(serde_json::from_value::<ReliefGrooveParams>(edge_call()).is_ok());
}

/// A 30 mm shaft, 40 mm long, on a 40 mm shoulder 20 mm long, as one body called Shaft.
fn shaft(s: &mut solidcraft_engine::Session) {
    s.execute("solid.cylinder", &json!({"diameter": 30, "height": 40, "body_name": "Shaft"})).unwrap();
    s.execute("solid.cylinder", &json!({"diameter": 40, "height": 20, "base": [0, 0, 40], "operation": "join"})).unwrap();
}

/// The reply matches `ReliefGrooveAdded` for a size the diameter takes, a named size of form F, custom numbers,
/// and in Warn mode with a misspelt key.
#[test]
fn the_reply_matches_its_schema() {
    let schema = output_schema_for::<ReliefGrooveAdded>();
    let schema = schema.as_value();

    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    shaft(&mut s);
    let r = s.execute("relief_groove.insert", &edge_call()).unwrap();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    assert_eq!((r["size"].clone(), r["designation"].clone()), (json!("0.8x0.3"), json!("DIN 509 - E 0.8 x 0.3")), "{r}");
    assert_eq!(r["changed_bodies"], json!(["Shaft"]), "{r}");

    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    shaft(&mut s);
    let r = s.execute("relief_groove.insert", &with(edge_call(), json!({"form": "F", "size": "0.6 x 0.3", "lenght": 1}))).unwrap();
    assert!(conforms(schema, schema, &r) && r.get("param_warnings").is_some(), "{r}");
    assert_eq!((r["size"].clone(), r["series"].clone()), (json!("0.6x0.3"), json!(2)), "{r}");

    // Custom numbers: no size, no designation, no hub chamfer from the table.
    let mut s = crate::session();
    shaft(&mut s);
    let custom = with(edge_call(), json!({"form": "F", "radius": 0.7, "depth": 0.25, "width": 2.2, "face_depth": 0.15}));
    let r = s.execute("relief_groove.insert", &custom).unwrap();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert!(r["size"].is_null() && r["designation"].is_null() && r["diameter_range"].is_null() && r["mating_chamfer"].is_null(), "{r}");
}
