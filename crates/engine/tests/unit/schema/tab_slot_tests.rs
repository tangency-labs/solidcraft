use solidcraft_derive::json;

use super::{TabSlotParams, TabSlotResult};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<TabSlotParams>(),
        &[
            "bit_diameter",
            "body_name",
            "body_names",
            "clearance",
            "count",
            "end_distance",
            "name",
            "next_plate_key",
            "participants",
            "protrusion",
            "relief",
            "relief_side",
            "relief_tab_roots",
            "seed",
            "slot_plate_features",
            "slot_plates",
            "spacing",
            "tab_plate_features",
            "tab_plates",
            "tab_width",
            "thickness_clearance",
            "tip_chamfer",
            "width_jitter",
        ],
    );
}

#[test]
fn the_contract_refuses_what_the_handler_refuses() {
    let schema = input_schema_for::<TabSlotParams>();
    let root = schema.as_value();
    let ok = json!({"tab_plates": ["Wall", {"body": "Back", "near": [0, 0, 0]}], "slot_plates": ["Bottom"], "count": 3, "clearance": "0.1 mm"});
    assert!(conforms(root, root, &ok));
    // The feature lists alone stand for the plates of their side.
    let by_features = json!({"tab_plate_features": ["WallPat"], "slot_plate_features": ["BottomPat"], "count": 3});
    assert!(conforms(root, root, &by_features), "{by_features}");
    for bad in [json!({"slot_plates": ["Bottom"]}), json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "extra": 1})] {
        assert!(!conforms(root, root, &bad), "{bad}");
    }
}

#[test]
fn the_reply_is_a_tab_slot_result() {
    let mut s = crate::session();
    for (id, p) in [
        ("solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 6, "body_name": "Bottom", "operation": "new"})),
        ("solid.box", json!({"corner": [20, 30, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall", "operation": "new"})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let reply = s.execute("solid.tab_slot", &json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "count": 3})).unwrap();
    let schema = output_schema_for::<TabSlotResult>();
    let root = schema.as_value();
    assert!(conforms(root, root, &reply), "{reply}");
    assert_eq!(reply["tabs"].as_u64(), Some(3), "{reply}");
}

/// A plate given as an object lists its `key` beside `body` and `near`, as the handler reads it.
#[test]
fn a_plate_object_lists_its_key() {
    fn plate_properties(v: &serde_json::Value) -> Option<&serde_json::Map<String, serde_json::Value>> {
        if let Some(p) = v.get("properties").and_then(|p| p.as_object()).filter(|p| p.contains_key("body") && p.contains_key("near")) {
            return Some(p);
        }
        match v {
            serde_json::Value::Object(o) => o.values().find_map(plate_properties),
            serde_json::Value::Array(a) => a.iter().find_map(plate_properties),
            _ => None,
        }
    }
    let schema = input_schema_for::<TabSlotParams>();
    let plate = plate_properties(schema.as_value()).expect("a plate object in the schema");
    assert!(plate.contains_key("key"), "{plate:?}");
}

/// Edit Feature sends a Tab and Slot's plate keys and stored `next_plate_key` back with its
/// parameters: those parameters conform to the input schema, and the edit builds under the strict
/// check.
#[test]
fn an_edited_tab_slots_parameters_conform_to_its_schema() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    for (id, p) in [
        ("solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 6, "body_name": "Bottom", "operation": "new"})),
        ("solid.box", json!({"corner": [20, 30, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall", "operation": "new"})),
        ("solid.tab_slot", json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "count": 3, "name": "Joints"})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.execute("timeline.edit", &json!({"feature": "Joints", "set": {"count": 2}})).unwrap_or_else(|e| panic!("timeline.edit: {e}"));
    let p = json!({"tab_plates": [{"body": "Wall", "key": 1}], "slot_plates": [{"body": "Bottom", "key": 2}], "count": 2, "next_plate_key": 3});
    let schema = input_schema_for::<TabSlotParams>();
    let root = schema.as_value();
    assert!(conforms(root, root, &p), "{p}");
    let id = s.doc.features.last().map(|f| f.id).expect("the Tab and Slot");
    s.execute("timeline.redefine", &json!({"feature": id, "command": "solid.tab_slot", "params": p}))
        .unwrap_or_else(|e| panic!("timeline.redefine: {e}"));
}
