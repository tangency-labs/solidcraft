use serde_json::Value;
use solidcraft_derive::json;

use super::{FastenerRationalize, FastenerRationalizeParams};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

#[test]
fn schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<FastenerRationalizeParams>(), &["max_extension_mm", "max_orphan_count"]);
}

/// The reply of an empty design and of one with two SKUs match the output schema, and a misspelt
/// key is refused in strict.
#[test]
fn rationalize_replies_with_its_schema() {
    let schema = output_schema_for::<FastenerRationalize>();
    let schema = schema.as_value();
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let r = run(&mut s, "inspect.fastener_rationalize", json!({}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    for x in [10, 30] {
        run(&mut s, "solid.hole", json!({"position": [x, 15, 10], "diameter": 6.4}));
    }
    run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [13.2, 15, 10]}));
    run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16, "at": [33.2, 15, 10]}));
    let r = run(&mut s, "inspect.fastener_rationalize", json!({"max_orphan_count": 1, "max_extension_mm": 4}));
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    assert_eq!((r["total_fasteners"].as_u64(), r["unique_skus"].as_u64()), (Some(2), Some(2)), "{r}");
    let mut strict = Session { param_check: ParamCheck::Strict, ..Session::default() };
    assert!(strict.execute("inspect.fastener_rationalize", &json!({"max_orphan": 2})).is_err());
    assert!(strict.execute("inspect.fastener_rationalize", &json!({"max_orphan_count": 2})).is_ok());
}
