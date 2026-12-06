use serde_json::{Value, json};

use super::{FastenerChecks, FastenerChecksParams};
use crate::Session;
use crate::schema::parts::InsertedPart;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A 40 x 30 x 10 plate with two 6.4 mm holes through its top face: a point on each hole's rim.
fn plate(s: &mut Session) -> [[f64; 3]; 2] {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(s, "solid.hole", json!({"position": [10, 15, 10], "diameter": 6.4}));
    run(s, "solid.hole", json!({"position": [30, 15, 10], "diameter": 6.4}));
    [[13.2, 15.0, 10.0], [33.2, 15.0, 10.0]]
}

#[test]
fn the_schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<FastenerChecksParams>(), &["check_tool_clearance", "fasteners", "min_edge_distance_mm"]);
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[("inspect.fastener_checks", json!({"fasteners": ["Nope"]}))]);
    // A length or a flag that is none is refused with the check off and in strict, by both commands.
    for (id, extra) in [
        ("inspect.fastener_checks", json!({"min_edge_distance_mm": -1})),
        ("inspect.fastener_checks", json!({"min_edge_distance_mm": "wide"})),
        ("inspect.fastener_checks", json!({"check_tool_clearance": "yes"})),
        ("parts.fastener", json!({"family": "washer", "size": "M6", "min_edge_distance_mm": -1})),
        ("parts.fastener", json!({"family": "washer", "size": "M6", "check_tool_clearance": 1})),
    ] {
        for (level, name) in [(ParamCheck::Off, "off"), (ParamCheck::Strict, "strict")] {
            let mut s = Session { param_check: level, ..Session::default() };
            assert!(s.execute(id, &extra).is_err(), "{id} {extra} with the check {name}");
        }
    }
}

/// The checks, alone and in a fastener insert, reply as their output schemas say, in Warn
/// without warnings for good calls and with them for a misspelt key.
#[test]
fn the_checks_reply_with_their_schemas() {
    let (checks, inserted) = (output_schema_for::<FastenerChecks>(), output_schema_for::<InsertedPart>());
    let matches = |schema: &schemars::Schema, r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let holes = plate(&mut s);
    let r = run(&mut s, "inspect.fastener_checks", json!({}));
    matches(&checks, &r, false);
    assert_eq!(r["fasteners"], json!([]), "no fastener yet: {r}");
    let r = run(
        &mut s,
        "parts.fastener",
        json!({"family": "hex_bolt", "size": "M6", "length": 16, "at": holes, "min_edge_distance_mm": 8, "check_tool_clearance": true}),
    );
    matches(&inserted, &r, false);
    assert_eq!(r["checks"].as_array().map(Vec::len), Some(2), "{r}");
    let r = run(&mut s, "inspect.fastener_checks", json!({"min_edge_distance_mm": 8, "check_tool_clearance": true}));
    matches(&checks, &r, false);
    assert_eq!(r["fasteners"].as_array().map(Vec::len), Some(2), "{r}");
    matches(&checks, &run(&mut s, "inspect.fastener_checks", json!({"min_edge": 8})), true);
    matches(&inserted, &run(&mut s, "parts.fastener", json!({"family": "washer", "size": "M6", "min_edge_distance": 8})), true);
}
