use serde_json::Value;
use solidcraft_derive::json;

use super::{SelectionGetParams, SelectionGetResult};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A box with its body selected, and its first feature selected too.
fn box_selected(s: &mut Session) {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    let name = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
    run(s, "select.set", json!({"items": [{"type": "body", "name": name}, {"type": "feature", "id": 1}]}));
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<SelectionGetParams>(), &["detail"]);
}

/// A call that fails today gets the same message in strict.
#[test]
fn strict_keeps_todays_errors() {
    for p in [json!({"detail": "yes"}), json!({"detail": 1}), json!({"detail": []}), json!({"detail": {}})] {
        let error = |level: ParamCheck| {
            let mut s = crate::schema::tests::session_at(level);
            s.execute("selection.get", &p).err().map(|e| e.to_string())
        };
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{p}");
    }
    // `null` is the default, in every mode.
    for level in ParamCheck::ALL {
        let mut s = crate::schema::tests::session_at(level);
        assert!(s.execute("selection.get", &json!({"detail": null})).is_ok());
    }
}

#[test]
fn joint_origin_selection_checks_the_name_and_resolves_its_world_position() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    run(&mut s, "joint.origin", json!({"occurrence":0,"point":[3,4,5],"name":"Seat"}));
    let seat = json!({"type":"joint_origin","name":"Seat"});
    run(&mut s, "select.set", json!({"items":[seat,seat]}));
    let reply = run(&mut s, "selection.get", json!({}));
    let schema = output_schema_for::<SelectionGetResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["count"], 1);
    let item = &reply["items"][0];
    assert_eq!(item["kind"], "joint_origin");
    assert_eq!(item["position"], json!([3.0, 4.0, 5.0]));
    assert_eq!(item["visible"], true);
    for invalid in [json!({"type":"joint_origin"}), json!({"type":"joint_origin","name":"seat"})] {
        assert!(s.execute("select.set", &json!({"items":[invalid]})).is_err());
    }
    let identity = run(&mut s, "selection.get", json!({"detail":false}));
    assert_eq!(identity["items"], json!([{"type":"joint_origin","kind":"joint_origin","name":"Seat"}]));
}

/// #15900: the reply as the output schema says, in Warn without warnings for good calls and with
/// them for a misspelt key; with nothing selected, with items resolved, and without detail.
#[test]
fn selection_get_replies_with_its_schema() {
    let schema = output_schema_for::<SelectionGetResult>();
    let matches = |r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    matches(&run(&mut s, "selection.get", json!({})), false);
    box_selected(&mut s);
    let r = run(&mut s, "selection.get", json!({}));
    matches(&r, false);
    assert_eq!(r["count"], 2, "{r}");
    assert_eq!(r["items"][0]["kind"], "body", "{r}");
    assert!(r["items"][0]["volume_mm3"].is_number() || r["items"][0]["feature"].is_object(), "detail resolved the body: {r}");
    let r = run(&mut s, "selection.get", json!({"detail": false}));
    matches(&r, false);
    assert!(r["items"][0].get("feature").is_none(), "no detail, no resolved fields: {r}");
    matches(&run(&mut s, "selection.get", json!({"detial": false})), true);
}
