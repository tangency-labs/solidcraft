use serde_json::{Value, json};

use super::{
    GroupCloseParams, GroupCloseResult, GroupOpenParams, GroupOpenResult, GroupParams, GroupPropertiesParams, GroupResult, UngroupParams,
    UngroupResult,
};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A sketch being edited with a rectangle l1…l4 and a circle c1.
fn sketch_with_profile(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(s, "sketch.circle.center", json!({"center": [20, 10], "radius": 5}));
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<GroupParams>(), &["curves", "name", "origin", "scale", "show_constraints", "sketch"]);
    assert_keys(input_schema_for::<UngroupParams>(), &["group", "sketch"]);
    assert_keys(input_schema_for::<GroupPropertiesParams>(), &["add", "group", "name", "remove", "scale", "show_constraints", "sketch"]);
    assert_keys(input_schema_for::<GroupOpenParams>(), &["group", "sketch"]);
    assert_keys(input_schema_for::<GroupCloseParams>(), &["group", "sketch"]);
}

/// The curves of a new group, and the group every other command but Close Group acts on, are
/// required; Close Group finds the open group by itself.
#[test]
fn the_schemas_name_what_each_command_requires() {
    let required = |v: Value| v["required"].clone();
    assert_eq!(required(input_schema_for::<GroupParams>().as_value().clone()), json!(["curves"]));
    assert_eq!(required(input_schema_for::<UngroupParams>().as_value().clone()), json!(["group"]));
    assert_eq!(required(input_schema_for::<GroupPropertiesParams>().as_value().clone()), json!(["group"]));
    assert_eq!(required(input_schema_for::<GroupOpenParams>().as_value().clone()), json!(["group"]));
    assert_eq!(required(input_schema_for::<GroupCloseParams>().as_value().clone()), Value::Null);
}

/// A call that fails today gets the same message in strict.
#[test]
fn strict_keeps_todays_errors() {
    for (id, p) in [
        ("sketch.group.make", json!({"curves": ["l1"], "scale": "huge"})),
        ("sketch.group.make", json!({"curves": ["l1"], "scale": 3})),
        ("sketch.group.make", json!({"curves": 5})),
        ("sketch.group.make", json!({"curves": [1]})),
        ("sketch.group.make", json!({"curves": ["nope"]})),
        ("sketch.group.make", json!({"curves": ["l1"], "origin": 4})),
        ("sketch.group.make", json!({"curves": ["l1"], "origin": "nope"})),
        ("sketch.group.make", json!({"curves": ["l1"], "name": []})),
        ("sketch.group.ungroup", json!({"group": "grp9"})),
        ("sketch.group.ungroup", json!({"group": 9})),
        ("sketch.group.properties", json!({"group": "grp9"})),
        ("sketch.group.properties", json!({"group": "grp9", "scale": "big"})),
        ("sketch.group.properties", json!({"group": "grp9", "add": 3})),
        ("sketch.group.properties", json!({"group": "grp9", "show_constraints": true})),
        ("sketch.group.open", json!({"group": "grp9"})),
        ("sketch.group.open", json!({"group": 9})),
        ("sketch.group.open", json!({})),
        ("sketch.group.close", json!({})),
        ("sketch.group.close", json!({"group": "grp9"})),
        ("sketch.group.close", json!({"group": 9})),
    ] {
        let error = |level: ParamCheck| {
            let mut s = Session { param_check: level, ..Session::default() };
            sketch_with_profile(&mut s);
            s.execute(id, &p).err().map(|e| e.to_string())
        };
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{id} {p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{id} {p}");
    }
}

/// The replies of Make Group, Group Properties and Ungroup match their schemas, in Warn without
/// warnings for good calls.
#[test]
fn group_commands_reply_with_their_schemas() {
    let matches = |schema: schemars::Schema, r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    sketch_with_profile(&mut s);
    let made = run(&mut s, "sketch.group.make", json!({"curves": ["l1", "l2", "l3", "l4", "c1"], "scale": "free", "name": "Plate"}));
    matches(output_schema_for::<GroupResult>(), &made, false);
    let edited = run(&mut s, "sketch.group.properties", json!({"group": made["group"], "scale": "fixed", "remove": ["c1"]}));
    matches(output_schema_for::<GroupResult>(), &edited, false);
    let shown = run(&mut s, "sketch.group.properties", json!({"group": made["group"], "show_constraints": true}));
    matches(output_schema_for::<GroupResult>(), &shown, false);
    let opened = run(&mut s, "sketch.group.open", json!({"group": made["group"]}));
    matches(output_schema_for::<GroupOpenResult>(), &opened, false);
    let closed = run(&mut s, "sketch.group.close", json!({}));
    matches(output_schema_for::<GroupCloseResult>(), &closed, false);
    let ungrouped = run(&mut s, "sketch.group.ungroup", json!({"group": made["group"]}));
    matches(output_schema_for::<UngroupResult>(), &ungrouped, false);
    let again = run(&mut s, "sketch.group.make", json!({"curves": "c1", "sketch": "Profile", "colour": "red"}));
    matches(output_schema_for::<GroupResult>(), &again, true);
}
