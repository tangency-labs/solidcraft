use solidcraft_derive::json;

use super::LatticeParams;
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<LatticeParams>(), &["fill", "grade", "level", "max", "min", "name", "radius", "size", "tolerance"]);
}

#[test]
fn the_input_schema_takes_what_the_command_takes() {
    let schema = input_schema_for::<LatticeParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({"fill": "octet", "size": 5, "radius": 0.5, "min": [0, 0, 0], "max": [20, 20, 20]}), true),
        (json!({"fill": "body_centred", "size": 5, "radius": 0.5, "min": [0, 0, 0], "max": [1, 1, 1]}), true),
        (json!({"fill": "face_centred", "size": 5, "radius": 0.5, "min": [0, 0, 0], "max": [1, 1, 1]}), true),
        (json!({"fill": "body_centered", "size": 5, "radius": 0.5, "min": [0, 0, 0], "max": [1, 1, 1]}), false),
        (json!({"fill": "gyroid", "size": 8, "level": 0.3, "min": [0, 0, 0], "max": [16, 16, 16], "tolerance": 0.25, "name": "Core"}), true),
        (
            json!({"fill": "cubic", "size": 5, "radius": 0.4, "grade": {"from": [0, 0, 0], "to": [0, 0, 20], "end": 0.8}, "min": [0, 0, 0], "max": [20, 20, 20]}),
            true,
        ),
        (json!({"fill": "cubic", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1]}), false),
        (json!({"fill": "cubic", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1], "radius": null}), false),
        (json!({"fill": "cubic", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1], "radius": 0.5, "level": 0.3}), false),
        (json!({"fill": "gyroid", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1], "radius": 0.5}), false),
        (json!({"fill": "gyroid", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1], "radius": null}), false),
        (json!({"fill": "cubic", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1], "radius": 0.5, "level": null}), false),
        (json!({"fill": "gyroid", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1]}), true),
        (json!({"fill": "octet", "radius": 0.5, "min": [0, 0, 0], "max": [1, 1, 1]}), false),
        (json!({"fill": "octet", "size": 5, "radius": 0.5, "min": [0, 0], "max": [1, 1, 1]}), false),
        (json!({"fill": "octet", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1], "radius": 0.5, "colour": "red"}), false),
        (json!({"fill": "octet", "size": 5, "min": [0, 0, 0], "max": [1, 1, 1], "radius": 0.5, "grade": {"from": [0, 0, 0], "end": 1}}), false),
    ] {
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

#[test]
fn the_output_schema_holds_the_proofs() {
    let command = crate::cmd::find_command("solid.lattice").unwrap();
    let schema = command.output.unwrap()();
    let schema = schema.as_value();
    let mut s = Session::default();
    let reply = s.execute("solid.lattice", &params()).unwrap();
    assert!(conforms(schema, schema, &reply), "{reply}");
    for key in ["deviation", "volume_min", "volume_max"] {
        let mut missing = reply.clone();
        missing.as_object_mut().unwrap().remove(key).unwrap();
        assert!(!conforms(schema, schema, &missing), "{key} is optional");
        let mut wrong = reply.clone();
        wrong[key] = json!("0.25");
        assert!(!conforms(schema, schema, &wrong), "{key} accepts strings");
    }
}

fn params() -> serde_json::Value {
    json!({"fill": "cubic", "size": 4, "radius": 0.5, "min": [0, 0, 0], "max": [4, 4, 4], "tolerance": 0.25})
}

#[test]
fn every_parameter_mode_rejects_extra_keys_and_nulls() {
    let schema = input_schema_for::<LatticeParams>();
    let schema = schema.as_value();
    for mode in ParamCheck::ALL {
        let mut s = Session { param_check: mode, ..Session::default() };
        let mut misspelled = params();
        misspelled["fill"] = json!("body_centered");
        let error = s.execute("solid.lattice", &misspelled).unwrap_err().to_string();
        assert!(error.contains("body_centered"), "{error}");
        for (key, value) in
            [("body_name", json!("Altered")), ("body_names", json!(["Altered"])), ("participants", json!(["*"])), ("touching", json!("one_body"))]
        {
            let mut p = params();
            p[key] = value;
            assert!(!conforms(schema, schema, &p), "{p}");
            let error = s.execute("solid.lattice", &p).unwrap_err().to_string();
            assert!(error.contains(key), "{error}");
        }
        for (fill, key) in [
            ("cubic", "level"),
            ("cubic", "radius"),
            ("gyroid", "radius"),
            ("gyroid", "level"),
            ("cubic", "grade"),
            ("cubic", "tolerance"),
            ("cubic", "name"),
        ] {
            let mut p = params();
            p["fill"] = json!(fill);
            if fill == "gyroid" {
                p.as_object_mut().unwrap().remove("radius");
            }
            p[key] = serde_json::Value::Null;
            assert!(!conforms(schema, schema, &p), "{p}");
            let error = s.execute("solid.lattice", &p).unwrap_err().to_string();
            assert!(error.contains(key), "{error}");
        }
        let mut p = params();
        p["grade"] = json!({"from": [0, 0, 0], "to": [0, 0, 4], "start": 0.7, "end": 0.6});
        assert!(!conforms(schema, schema, &p), "{p}");
        let error = s.execute("solid.lattice", &p).unwrap_err().to_string();
        assert!(error.contains("start"), "{error}");
        assert!(s.doc.features.is_empty());
    }
}
