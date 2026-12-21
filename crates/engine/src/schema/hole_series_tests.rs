use serde_json::json;

use super::{HoleSeriesParams, HoleSeriesResult};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<HoleSeriesParams>(),
        &["body_name", "body_names", "faces", "flip", "name", "participants", "points", "sketch", "stages"],
    );
}

#[test]
fn the_contract_refuses_what_the_handler_refuses() {
    let schema = input_schema_for::<HoleSeriesParams>();
    let root = schema.as_value();
    let sketch = json!({
        "sketch": "Pts",
        "points": ["a", "b"],
        "flip": false,
        "stages": [
            {"body": "TopPlate", "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": "3 mm"},
            {"body": "MidSpacer", "clearance": "M6", "fit": "close"},
            {"body": "BaseBlock", "thread": "M6", "depth": 12, "modeled": true, "ease_out": "standard"}
        ]
    });
    let faces = json!({
        "faces": [[33, 10, 43], {"point": [3, 4, 5], "body": "LinearRail"}],
        "flip": true,
        "stages": [{"body": "CarriagePlate", "diameter": "4.5 mm"}],
        "name": "Series"
    });
    for ok in [&sketch, &faces] {
        assert!(conforms(root, root, ok), "{ok}");
    }
    for bad in [
        json!({"sketch": "Pts"}),
        json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6}], "extra": 1}),
        json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "colour": "red"}]}),
        json!({"sketch": "Pts", "stages": [{"diameter": 6}]}),
        json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "type": "round"}]}),
        json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "hand": "up"}]}),
    ] {
        assert!(!conforms(root, root, &bad), "{bad}");
    }
}

#[test]
fn the_reply_is_a_hole_series_result() {
    let mut s = Session::default();
    for (id, p) in [
        ("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 20, "body_name": "BaseBlock", "operation": "new"})),
        ("solid.box", json!({"corner": [0, 0, 20], "length": 60, "width": 20, "height": 8, "body_name": "MidSpacer", "operation": "new"})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 28], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"})),
        ("sketch.point", json!({"point": [15, 10], "id": "a"})),
        ("sketch.finish", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let reply = s
        .execute(
            "solid.hole_series",
            &json!({"sketch": "Pts", "stages": [{"body": "MidSpacer", "diameter": 6}, {"body": "BaseBlock", "diameter": 5, "depth": 10}]}),
        )
        .unwrap();
    let schema = output_schema_for::<HoleSeriesResult>();
    let root = schema.as_value();
    assert!(conforms(root, root, &reply), "{reply}");
    assert_eq!(reply["stages"], json!([{"body": "MidSpacer", "cut": true}, {"body": "BaseBlock", "cut": true}]), "{reply}");
}
