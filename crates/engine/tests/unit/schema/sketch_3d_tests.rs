use serde_json::Value;
use solidcraft_derive::json;

use super::{
    AlongAxisParams, AlongAxisResult, Arc3dParams, ControlSpline3dParams, Create3dParams, Create3dResult, Curves3dResult, Line3dParams, Move3dParams,
    Move3dResult, OnPlaneParams, OnPlaneResult, Point3dParams, Point3dResult, Spline3dParams,
};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<Create3dParams>(), &["name", "view"]);
    assert_keys(input_schema_for::<Line3dParams>(), &["ids", "points", "sketch"]);
    assert_keys(input_schema_for::<Spline3dParams>(), &["points", "sketch"]);
    assert_keys(input_schema_for::<ControlSpline3dParams>(), &["points", "sketch"]);
    assert_keys(input_schema_for::<Arc3dParams>(), &["end", "id", "sketch", "start", "through"]);
    assert_keys(input_schema_for::<Point3dParams>(), &["point", "sketch"]);
    assert_keys(input_schema_for::<Move3dParams>(), &["by", "index", "nearest", "point", "sketch", "to", "wire"]);
}

#[test]
fn strict_keeps_todays_errors() {
    let many: Vec<Value> = (0..501).map(|i| json!([i, 0, 0])).collect();
    assert_strict_keeps_todays_errors(&[
        ("sketch.line3d", json!({})),
        ("sketch.line3d", json!({"points": null})),
        ("sketch.line3d", json!({"points": "x"})),
        ("sketch.line3d", json!({"points": {"0": [0, 0, 0]}})),
        ("sketch.line3d", json!({"points": []})),
        ("sketch.line3d", json!({"points": [[0, 0, 0]]})),
        ("sketch.line3d", json!({"points": many})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 2]]})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], "a"]})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "ids": [1]})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "ids": ["a|b"]})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1]], "sketch": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1]], "sketch": -1})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1]], "sketch": 1.5})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 1]], "sketch": [1]})),
        ("sketch.spline3d", json!({})),
        ("sketch.spline3d", json!({"points": [[0, 0, 0]]})),
        ("sketch.spline3d", json!({"points": 5})),
        ("sketch.spline3d", json!({"points": [[0, 0, 0], [1, 1]]})),
        ("sketch.spline3d.control_point", json!({})),
        ("sketch.spline3d.control_point", json!({"points": null})),
        ("sketch.spline3d.control_point", json!({"points": 5})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1]]})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1], [2, 0]]})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1], [true, 0, 3]]})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1], [2, 0, 3]], "sketch": true})),
        ("sketch.arc3d", json!({})),
        ("sketch.arc3d", json!({"start": [0, 0, 0]})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 0, 1]})),
        ("sketch.arc3d", json!({"start": null, "through": [0, 0, 1], "end": [1, 0, 0]})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 0, 1], "end": [1, 0, 0], "id": null})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 0, 1], "end": [1, 0, 0], "id": "a|b"})),
        ("sketch.arc3d", json!({"start": [0, 0], "through": [0, 0, 1], "end": [1, 0, 0]})),
        ("sketch.arc3d", json!({"start": "a", "through": [0, 0, 1], "end": [1, 0, 0]})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 0], "end": [1, 0, 0]})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 0, 1], "end": [1, 0]})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 0, 1], "end": [1, 0, 0], "sketch": true})),
        ("sketch.point3d", json!({})),
        ("sketch.point3d", json!({"point": null})),
        ("sketch.point3d", json!({"point": [1, 2]})),
        ("sketch.point3d", json!({"point": "1,2,3"})),
        ("sketch.point3d", json!({"point": [1, 2, 3], "sketch": {}})),
        // A coordinate may be an expression (#10608), but neither a flag nor blank text.
        ("sketch.line3d", json!({"points": [[0, 0, 0], [true, 0, 1]]})),
        ("sketch.point3d", json!({"point": [1, " ", 3]})),
        ("sketch.move3d", json!({})),
        ("sketch.move3d", json!({"wire": 3, "to": [0, 0, 0]})),
        ("sketch.move3d", json!({"wire": null, "to": [0, 0, 0]})),
        ("sketch.move3d", json!({"wire": "w1", "index": -1, "to": [0, 0, 0]})),
        ("sketch.move3d", json!({"wire": "w1", "index": 500, "to": [0, 0, 0]})),
        ("sketch.move3d", json!({"wire": "w1", "index": 1.5, "to": [0, 0, 0]})),
        ("sketch.move3d", json!({"wire": "w1", "index": "1", "to": [0, 0, 0]})),
        ("sketch.move3d", json!({"wire": "w1", "index": null, "to": [0, 0, 0]})),
        ("sketch.move3d", json!({"wire": "w1", "to": [0, 0]})),
        ("sketch.move3d", json!({"wire": "w1", "to": null})),
        ("sketch.move3d", json!({"wire": "w1", "by": "up"})),
        ("sketch.move3d", json!({"wire": "w1", "by": null})),
        ("sketch.move3d", json!({"wire": "w1", "to": [0, 0, 0], "by": [1]})),
        ("sketch.move3d", json!({"wire": "w1", "to": [0, 0, 0], "sketch": true})),
        ("sketch.move3d", json!({"wire": "w1", "to": [0, 0, 0], "nearest": 1})),
        ("sketch.move3d", json!({"wire": "w1", "to": [0, 0, 0], "nearest": null})),
    ]);
}

/// A session with a 3D sketch being edited, and the ids of a drawn line's curves.
fn three_d(level: ParamCheck) -> (Session, Vec<String>) {
    let mut s = crate::schema::tests::session_at(level);
    for (id, p) in [("sketch.create", json!({"plane": "XY", "name": "Path"})), ("sketch.options", json!({"sketch_3d": true}))] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let drawn = s.execute("sketch.line3d", &json!({"points": [[0, 0, 0], [0, 0, 10], [10, 0, 10]]})).unwrap_or_else(|e| panic!("{e}"));
    let ids = drawn["curves"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect();
    (s, ids)
}

/// Calls the handlers take today (every form of each key, `null` for `sketch`) get no issue from
/// the contracts; calls they refuse are refused by strict with the same message.
#[test]
fn the_types_read_each_key_as_the_handlers_do() {
    let (_, ids) = three_d(ParamCheck::Off);
    let wire = ids[0].clone();
    let cases = [
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]]})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "ids": "post"})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1], [1, 1, 2]], "ids": ["base", "post"]})),
        ("sketch.line3d", json!({"points": [{"x": 0, "y": 0, "z": 0}, [1, 1, 1], [2, 2, 2]], "sketch": null})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "sketch": "Path"})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "sketch": 9999})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "sketch": "no such sketch"})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [1e9, 1, 1]]})),
        ("sketch.line3d", json!({"points": (0..500).map(|i| json!([i, 0, 0])).collect::<Vec<_>>()})),
        ("sketch.spline3d", json!({"points": [[0, 0, 0], [1, 1, 1], [2, 0, 3]]})),
        ("sketch.spline3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "sketch": null})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1], [2, 0, 3]]})),
        ("sketch.spline3d.control_point", json!({"points": [{"x": 0, "y": 0, "z": 0}, [1, 1, 1], [2, 0, 3], [4, 4, 4]], "sketch": null})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1], [2, 0, 3]], "sketch": "Path"})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1], [2, 0, 3]], "sketch": "no such sketch"})),
        ("sketch.spline3d.control_point", json!({"points": [[0, 0, 0], [1, 1, 1], [1e9, 0, 3]]})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10]})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10], "id": "bend"})),
        ("sketch.arc3d", json!({"start": {"x": 0, "y": 0, "z": 0}, "through": [0, 5, 10], "end": [10, 0, 10], "sketch": null})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10], "sketch": "Path"})),
        ("sketch.arc3d", json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10], "sketch": "no such sketch"})),
        ("sketch.point3d", json!({"point": [3, 4, 5]})),
        ("sketch.point3d", json!({"point": {"x": 3, "y": 4, "z": 5}, "sketch": "Path"})),
        ("sketch.move3d", json!({"wire": wire, "to": [1, 2, 3]})),
        ("sketch.move3d", json!({"wire": wire, "index": 1, "by": [1, 0, 0]})),
        ("sketch.move3d", json!({"wire": wire, "index": 0, "to": [1, 2, 3], "by": [1, 0, 0]})),
        ("sketch.move3d", json!({"wire": wire, "by": {"x": 1, "y": 0, "z": 0}, "sketch": null})),
        ("sketch.move3d", json!({"wire": wire, "by": [1, 0, 0], "to": null})),
        ("sketch.move3d", json!({"wire": wire, "to": [1, 2, 3], "nearest": true})),
        ("sketch.move3d", json!({"wire": wire})),
        ("sketch.move3d", json!({"wire": "no such wire", "to": [1, 2, 3]})),
        ("sketch.move3d", json!({"wire": wire, "index": 7, "to": [1, 2, 3]})),
    ];
    for (id, p) in cases {
        let (mut off, _) = three_d(ParamCheck::Off);
        let (mut strict, _) = three_d(ParamCheck::Strict);
        let (mut warn, _) = three_d(ParamCheck::Warn);
        let today = off.execute(id, &p).map_err(|e| e.to_string());
        let checked = strict.execute(id, &p).map_err(|e| e.to_string());
        let warned = warn.execute(id, &p);
        let issues: Vec<_> = crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect();
        match &today {
            // A refusal the handler gives about the document (no such sketch, wire or point).
            Err(e) if issues.is_empty() => {
                let document = ["no sketch", "is not an editable drawn 3D curve", "has no drawn point", "give `to` or `by`"];
                assert!(document.iter().any(|m| e.contains(m)), "{id} {p}: refused for another reason: {e}");
                assert_eq!(checked.as_ref().err(), Some(e), "{id} {p}");
                assert!(warned.is_err(), "{id} {p}");
            }
            Err(e) => assert_eq!(checked.as_ref().err(), Some(e), "{id} {p}: {issues:?}"),
            Ok(reply) => {
                assert!(issues.is_empty(), "{id} {p}: {issues:?}");
                assert_eq!(checked.as_ref().ok(), Some(reply), "{id} {p}");
                assert_eq!(warned.ok().as_ref(), Some(reply), "{id} {p}");
            }
        }
    }
}

/// The schemas say what the handlers need: the keys they refuse without are required, `to` or
/// `by` is needed, and a point is `[x, y, z]` or `{x, y, z}`.
#[test]
fn the_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    let two = json!([[0, 0, 0], [1, 1, 1]]);
    for schema in [input_schema_for::<Line3dParams>(), input_schema_for::<Spline3dParams>()] {
        takes(
            schema,
            &[
                (json!({"points": two}), true),
                (json!({"points": [{"x": 0, "y": 0, "z": 0}, [1, 1, 1]], "sketch": "Path"}), true),
                (json!({"points": two, "sketch": 4}), true),
                (json!({}), false),
                (json!({"points": [[0, 0, 0]]}), false),
                (json!({"points": [[0, 0, 0], [1, 1]]}), false),
                (json!({"points": two, "sketch": true}), false),
                // Coordinates may be expressions over the design's parameters (#10608).
                (json!({"points": [["len / 2", 0, "shs"], {"x": 1, "y": "w", "z": 1}]}), true),
                (json!({"points": [[true, 0, 0], [1, 1, 1]]}), false),
            ],
        );
    }
    let three = json!([[0, 0, 0], [1, 1, 1], [2, 0, 3]]);
    takes(
        input_schema_for::<Line3dParams>(),
        &[
            (json!({"points": two, "ids": "post"}), true),
            (json!({"points": three, "ids": ["base", "post"]}), true),
            (json!({"points": two, "ids": [1]}), false),
        ],
    );
    takes(
        input_schema_for::<ControlSpline3dParams>(),
        &[
            (json!({"points": three}), true),
            (json!({"points": [{"x": 0, "y": 0, "z": 0}, [1, 1, 1], [2, "h", 3]], "sketch": "Path"}), true),
            (json!({"points": three, "sketch": 4}), true),
            (json!({}), false),
            // Two control points are a line: the curve needs three.
            (json!({"points": two}), false),
            (json!({"points": [[0, 0, 0], [1, 1, 1], [2, 0]]}), false),
            (json!({"points": three, "sketch": true}), false),
            (json!({"points": three, "degree": 3}), false),
        ],
    );
    takes(
        input_schema_for::<Point3dParams>(),
        &[
            (json!({"point": [1, 2, 3]}), true),
            (json!({"point": {"x": 1, "y": 2, "z": 3}}), true),
            (json!({}), false),
            (json!({"point": [1, 2]}), false),
            (json!({"point": ["h", 2, 3]}), true),
            (json!({"point": [1, null, 3]}), false),
        ],
    );
    takes(
        input_schema_for::<Arc3dParams>(),
        &[
            (json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10]}), true),
            (json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10], "id": "bend"}), true),
            (json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10], "id": null}), false),
            (json!({"start": {"x": 0, "y": 0, "z": 0}, "through": [0, 5, 10], "end": [10, 0, 10], "sketch": "Path"}), true),
            (json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10], "sketch": 4}), true),
            (json!({}), false),
            (json!({"start": [0, 0, 0], "through": [0, 5, 10]}), false),
            (json!({"start": [0, 0], "through": [0, 5, 10], "end": [10, 0, 10]}), false),
            (json!({"start": [0, 0, 0], "through": [0, 5, 10], "end": [10, 0, 10], "sketch": true}), false),
        ],
    );
    takes(
        input_schema_for::<Move3dParams>(),
        &[
            (json!({"wire": "w1", "to": [1, 2, 3]}), true),
            (json!({"wire": "w1", "by": [1, 2, 3], "index": 499}), true),
            (json!({"wire": "w1", "to": [1, 2, 3], "by": [1, 2, 3], "sketch": "Path"}), true),
            (json!({"to": [1, 2, 3]}), false),
            (json!({"wire": "w1"}), false),
            (json!({"wire": "w1", "to": [1, 2, 3], "index": 500}), false),
            (json!({"wire": "w1", "to": [1, 2, 3], "index": -1}), false),
            (json!({"wire": 3, "to": [1, 2, 3]}), false),
            (json!({"point": "l1.end", "by": [0, 0, 1]}), true),
            (json!({"point": "p3", "wire": "w1", "to": [1, 2, 3]}), false),
            (json!({"point": "p3", "index": 2, "to": [1, 2, 3]}), false),
            (json!({"point": 3, "to": [1, 2, 3]}), false),
            (json!({"point": "p3"}), false),
        ],
    );
}

fn matches(schema: schemars::Schema, id: &str, reply: &Value) {
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none(), "{id}: {reply}");
}

/// Each command, in Warn: the real reply matches its output schema and carries no warning.
#[test]
fn replies_match_the_output_schema() {
    let (mut s, _) = three_d(ParamCheck::Warn);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let line = run("sketch.line3d", json!({"points": [[0, 5, 0], [0, 5, 10], [10, 5, 10]]}));
    assert_eq!(line["curves"].as_array().map(Vec::len), Some(2), "{line}");
    matches(output_schema_for::<Curves3dResult>(), "sketch.line3d", &line);
    let by_name = run("sketch.line3d", json!({"points": [[0, 6, 0], [0, 6, 10]], "sketch": "Path"}));
    matches(output_schema_for::<Curves3dResult>(), "sketch.line3d", &by_name);
    let spline = run("sketch.spline3d", json!({"points": [[0, 8, 0], [5, 9, 5], [10, 8, 10]]}));
    assert_eq!(spline["curves"].as_array().map(Vec::len), Some(1), "{spline}");
    matches(output_schema_for::<Curves3dResult>(), "sketch.spline3d", &spline);
    let arc = run("sketch.arc3d", json!({"start": [0, 2, 0], "through": [5, 2, 6], "end": [10, 2, 0]}));
    assert_eq!(arc["curves"].as_array().map(Vec::len), Some(1), "{arc}");
    matches(output_schema_for::<Curves3dResult>(), "sketch.arc3d", &arc);
    let point = run("sketch.point3d", json!({"point": {"x": 3, "y": 4, "z": 5}}));
    assert!(point["point"].is_string(), "{point}");
    matches(output_schema_for::<Point3dResult>(), "sketch.point3d", &point);
    let curve = line["curves"][0].clone();
    for p in [
        json!({"wire": curve, "index": 1, "by": [0, 0, 5]}),
        json!({"wire": curve, "to": [1, 5, 1]}),
        json!({"wire": point["point"], "to": [3, 4, 6], "by": [9, 9, 9]}),
    ] {
        let moved = run("sketch.move3d", p);
        assert!(moved["moved"].as_u64().is_some_and(|n| n >= 1), "{moved}");
        matches(output_schema_for::<Move3dResult>(), "sketch.move3d", &moved);
    }
}

/// `sketch.create3d`, in Warn: with and without a name, the reply matches its output schema and
/// carries no warning; a key it does not take (a plane) is reported, and refused in Strict.
#[test]
fn create3d_reply_matches_its_schema_and_a_plane_is_no_key() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    for p in [json!({}), json!({"name": "Rail"}), json!({"name": null, "view": null})] {
        let made = s.execute("sketch.create3d", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(made["sketch"].as_u64().is_some() && made["sketching_view"].as_u64().is_some(), "{made}");
        matches(output_schema_for::<Create3dResult>(), "sketch.create3d", &made);
    }
    let warned = s.execute("sketch.create3d", &json!({"plane": "XZ"})).unwrap_or_else(|e| panic!("{e}"));
    let warnings = warned["param_warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.len() == 1 && warnings[0].as_str().is_some_and(|w| w.contains("unknown key")), "{warned}");
    let schema = output_schema_for::<Create3dResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &warned), "{warned}");
    s.param_check = ParamCheck::Strict;
    let refused = s.execute("sketch.create3d", &json!({"plane": "XZ"})).unwrap_err().to_string();
    assert!(refused.contains("plane"), "{refused}");
}

/// A misspelt key still runs in Warn, and says so, with a reply that still matches.
#[test]
fn a_misspelt_key_is_reported_in_warn() {
    let (mut s, ids) = three_d(ParamCheck::Warn);
    let calls = [
        ("sketch.line3d", json!({"points": [[0, 5, 0], [0, 5, 10]], "skech": "Path"})),
        ("sketch.spline3d", json!({"points": [[0, 5, 0], [0, 5, 10]], "skech": "Path"})),
        ("sketch.arc3d", json!({"start": [0, 5, 0], "through": [5, 5, 5], "end": [10, 5, 0], "skech": "Path"})),
        ("sketch.point3d", json!({"point": [1, 2, 3], "pont": [1, 2, 3]})),
        ("sketch.move3d", json!({"wire": ids[0], "to": [1, 2, 3], "inex": 1})),
    ];
    for (id, p) in calls {
        let reply = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        let warnings = reply["param_warnings"].as_array().cloned().unwrap_or_default();
        assert!(warnings.len() == 1 && warnings[0].as_str().is_some_and(|w| w.contains("unknown key")), "{id}: {reply}");
        let schema = match id {
            "sketch.point3d" => output_schema_for::<Point3dResult>(),
            "sketch.move3d" => output_schema_for::<Move3dResult>(),
            _ => output_schema_for::<Curves3dResult>(),
        };
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{id}: {reply}");
    }
}

/// The warning for what a key gets wrong is the handler's own wording.
#[test]
fn the_check_names_what_is_wrong_with_a_key() {
    let issues = |id: &str, p: Value| crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert_eq!(issues("sketch.line3d", json!({"points": [[0, 0, 0]]})), ["`points` needs 2 to 500 points"]);
    assert_eq!(issues("sketch.line3d", json!({"points": [[0, 0, 0], [1]]})), ["a point must be [x, y, z]"]);
    assert_eq!(issues("sketch.spline3d", json!({"points": 1})), ["`points` must list [x,y,z] points"]);
    assert_eq!(issues("sketch.arc3d", json!({"start": [1], "through": [0, 0, 1], "end": [1, 0, 0]})), ["`start` must be a point [x, y, z]"]);
    assert_eq!(issues("sketch.arc3d", json!({"start": [0, 0, 0], "through": "up", "end": [1, 0, 0]})), ["`through` must be a point [x, y, z]"]);
    assert_eq!(issues("sketch.point3d", json!({"point": [1]})), ["`point` must be a point [x, y, z]"]);
    assert_eq!(issues("sketch.move3d", json!({"wire": 1})), ["`wire` must be a 3D curve or point id"]);
    assert_eq!(issues("sketch.move3d", json!({"wire": "w", "index": 500})), ["`index` must be a fit point index below 500"]);
    assert_eq!(issues("sketch.move3d", json!({"wire": "w", "by": 1})), ["`by` must be [x,y,z]"]);
    assert_eq!(issues("sketch.line3d", json!({"points": [[0, 0, 0], [1, 1, 1]], "sketch": true})), ["`sketch` must be an id or a name"]);
}

#[test]
fn along_axis_schema_and_the_key_check_agree() {
    assert_keys(input_schema_for::<AlongAxisParams>(), &["axis", "line", "lines", "sketch"]);
    assert_keys(input_schema_for::<OnPlaneParams>(), &["plane", "point", "points", "sketch"]);
}

#[test]
fn along_axis_strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("sketch.constraint.along_axis", json!({"line": "w1"})),
        ("sketch.constraint.along_axis", json!({"line": "w1", "axis": "w"})),
        ("sketch.constraint.along_axis", json!({"line": 5, "axis": "x"})),
        ("sketch.constraint.along_axis", json!({"axis": "x"})),
        ("sketch.constraint.on_plane", json!({"point": "q1"})),
        ("sketch.constraint.on_plane", json!({"point": "q1", "plane": "xw"})),
        ("sketch.constraint.on_plane", json!({"plane": "xy"})),
    ]);
}

#[test]
fn along_axis_reply_matches_its_schema() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let l = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [10, 1, 2]]}));
    let line = l["curves"][0].as_str().unwrap_or_else(|| panic!("{l}")).to_string();
    let r = run(&mut s, "sketch.constraint.along_axis", json!({"line": line, "axis": "x"}));
    let schema = output_schema_for::<AlongAxisResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &r), "{r}");
}

#[test]
fn on_plane_reply_matches_its_schema() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let q = run(&mut s, "sketch.point3d", json!({"point": [1, 2, 3]}));
    let point = q["point"].as_str().unwrap_or_else(|| panic!("{q}")).to_string();
    let r = run(&mut s, "sketch.constraint.on_plane", json!({"point": point, "plane": "xy"}));
    let schema = output_schema_for::<OnPlaneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &r), "{r}");
}

#[test]
fn strict_takes_plane_and_axis_names_in_any_case() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let run = |s: &mut Session, id: &str, p: serde_json::Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let l = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [10, 1, 2]]}))["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.constraint.along_axis", json!({"line": l, "axis": "X"}));
    for (i, name) in ["XY", "xZ", "Zy"].into_iter().enumerate() {
        let q = run(&mut s, "sketch.point3d", json!({"point": [1 + i, 2, 3]}))["point"].as_str().unwrap_or_default().to_string();
        run(&mut s, "sketch.constraint.on_plane", json!({"point": q, "plane": name}));
    }
}

#[test]
fn plane_and_axis_names_publish_the_cases_they_take() {
    use crate::schema::sketch_3d::{AxisName, PlaneName, PlaneTarget};
    // The published pattern is any case, as the reader is.
    let pattern = |v: serde_json::Value| v["pattern"].as_str().unwrap_or_default().to_string();
    let plane = pattern(serde_json::to_value(schemars::schema_for!(PlaneName)).unwrap_or_default());
    let axis = pattern(serde_json::to_value(schemars::schema_for!(AxisName)).unwrap_or_default());
    assert!(plane.contains("[XxYy]") && plane.contains("[XxZz]"), "{plane}");
    assert_eq!(axis, "^[XxYyZz]$");
    for name in ["xy", "XY", "yX", "zx", "Zy"] {
        assert!(serde_json::from_value::<PlaneName>(json!(name)).is_ok(), "{name}");
    }
    for name in ["xw", "x", "xyz"] {
        assert!(serde_json::from_value::<PlaneName>(json!(name)).is_err(), "{name}");
    }
    // On Plane also takes a construction plane by name or a planar model face (#10616).
    for plane in [json!("xy"), json!("Plane1"), json!({"face": [1, 2, 3]}), json!({"face": [1, 2, 3], "body": "Body1"})] {
        assert!(serde_json::from_value::<PlaneTarget>(plane.clone()).is_ok(), "{plane}");
    }
    for plane in [json!(""), json!(5), json!({"face": [1, 2]}), json!({"face": [1, 2, 3], "edge": [0, 0, 0]}), json!({"body": "Body1"})] {
        assert!(serde_json::from_value::<PlaneTarget>(plane.clone()).is_err(), "{plane}");
    }
    for name in ["x", "Y", "z"] {
        assert!(serde_json::from_value::<AxisName>(json!(name)).is_ok(), "{name}");
    }
}

/// `sketch.blend_curve3d`: the schema requires both ends and takes text of the form
/// `<curve>.start` or `<curve>.end`, and `continuity` as `sketch.blend_curve` reads it (#34066);
/// strict refuses what the handler refuses, in its words; and a call the handler takes gets no
/// issue.
#[test]
fn blend_curve3d_reads_its_ends_as_its_handler_does() {
    use crate::schema::sketch_3d::{BlendCurve3dParams, CurveEnd};
    assert_keys(input_schema_for::<BlendCurve3dParams>(), &["a", "b", "continuity", "sketch"]);
    let schema = input_schema_for::<BlendCurve3dParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({"a": "w1.end", "b": "w2.start"}), true),
        (json!({"a": "w1.end", "b": "w2.start", "sketch": "Path"}), true),
        (json!({"a": "w1.end", "b": "w2.start", "continuity": "g3"}), true),
        (json!({"a": "w1.end"}), false),
        (json!({"b": "w2.start"}), false),
        (json!({"a": 1, "b": "w2.start"}), false),
    ] {
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
    assert_eq!(serde_json::from_value::<CurveEnd>(json!("w1.end")).ok(), Some(CurveEnd { curve: "w1".into(), at_end: true }));
    assert_eq!(serde_json::from_value::<CurveEnd>(json!("w1.start")).ok(), Some(CurveEnd { curve: "w1".into(), at_end: false }));
    for end in [json!("w1"), json!("w1.middle"), json!(".end"), json!(""), json!(5), json!(null), json!(["w1", "end"])] {
        assert!(serde_json::from_value::<CurveEnd>(end.clone()).is_err(), "{end}");
    }
    assert_strict_keeps_todays_errors(&[
        ("sketch.blend_curve3d", json!({})),
        ("sketch.blend_curve3d", json!({"a": "w1.end"})),
        ("sketch.blend_curve3d", json!({"b": "w1.end"})),
        ("sketch.blend_curve3d", json!({"a": null, "b": "w1.end"})),
        ("sketch.blend_curve3d", json!({"a": "w1.end", "b": 5})),
        ("sketch.blend_curve3d", json!({"a": "w1", "b": "w2.start"})),
        ("sketch.blend_curve3d", json!({"a": "w1.end", "b": "w2.middle"})),
        ("sketch.blend_curve3d", json!({"a": "w1.end", "b": "w2.start", "sketch": true})),
        ("sketch.blend_curve3d", json!({"a": "w1.end", "b": "w2.start", "continuity": "g5"})),
        ("sketch.blend_curve3d", json!({"a": "w1.end", "b": "w2.start", "continuity": 2})),
    ]);
    let ends = |ids: &[String]| json!({"a": format!("{}.start", ids[0]), "b": format!("{}.end", ids[1])});
    let (mut off, ids) = three_d(ParamCheck::Off);
    let (mut strict, _) = three_d(ParamCheck::Strict);
    let p = ends(&ids);
    assert!(crate::schema::issues("sketch.blend_curve3d", &p).is_empty());
    let mut g2 = p.clone();
    g2["continuity"] = json!("g2");
    assert!(crate::schema::issues("sketch.blend_curve3d", &g2).is_empty());
    let reply = off.execute("sketch.blend_curve3d", &p).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(strict.execute("sketch.blend_curve3d", &p).ok(), Some(reply.clone()));
    assert!(conforms(output_schema_for::<Curves3dResult>().as_value(), output_schema_for::<Curves3dResult>().as_value(), &reply), "{reply}");
}
