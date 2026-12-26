use serde_json::Value;
use solidcraft_derive::json;

use super::{CompareParams, Comparison};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<CompareParams>(),
        &["a", "align", "b", "clear", "color", "map", "max_points", "max_regions", "measure_regions", "spacing", "tolerance"],
    );
}

/// The handler reads the numbers and the colours before it looks for the bodies, so each of
/// these fails the same way on a design with none.
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("inspect.compare", json!({"tolerance": 0})),
        ("inspect.compare", json!({"tolerance": "x"})),
        ("inspect.compare", json!({"spacing": 2000})),
        ("inspect.compare", json!({"max_points": 1})),
        ("inspect.compare", json!({"max_regions": 0})),
        ("inspect.compare", json!({"color": 5})),
        ("inspect.compare", json!({"color": "red"})),
        ("inspect.compare", json!({"color": {"only_in_a": "#zz0000"}})),
        ("inspect.compare", json!({"color": {"only_in_b": [1, 2]}})),
        ("inspect.compare", json!({"a": 5})),
        ("inspect.compare", json!({"a": "A"})),
        ("inspect.compare", json!({})),
        ("inspect.compare", json!({"a": "X", "b": "Y"})),
    ]);
}

/// #10994: a comparison replies as its output schema says, in Warn without warnings for good
/// calls and with them for a misspelt key: a box and its copy (identical, no regions), and the
/// copy with a boss, compared with every key and coloured both ways.
#[test]
fn a_comparison_replies_with_its_schema() {
    let schema = output_schema_for::<Comparison>();
    let matches = |r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, 0, 0], "copy": true}));
    let r = run(&mut s, "inspect.compare", json!({}));
    matches(&r, false);
    assert!(r["identical"] == true && r["regions"] == json!([]) && r.get("colored_faces").is_none(), "{r}");
    run(&mut s, "solid.box", json!({"length": 6, "width": 5, "height": 2, "corner": [5, 5, 10], "operation": "join", "targets": ["A (2)"]}));
    let r = run(
        &mut s,
        "inspect.compare",
        json!({"a": "A", "b": "A (2)", "tolerance": 0.01, "spacing": 0.5, "max_points": 1e6, "max_regions": 10, "color": true}),
    );
    matches(&r, false);
    assert_eq!((r["regions"][0]["side"].as_str(), r["identical"].as_bool()), (Some("only_in_b"), Some(false)), "{r}");
    assert!(r["colored_faces"].as_u64().is_some_and(|n| n > 0), "{r}");
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)", "color": {"only_in_b": "#123456", "only_in_a": null}}));
    matches(&r, false);
    matches(&run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)", "color": false, "tolerence": 1})), true);
}

/// A `color` string in the published schema carries the same pattern the handler checks.
#[test]
fn the_color_string_has_a_pattern() {
    let schema = serde_json::to_string(&input_schema_for::<CompareParams>()).unwrap();
    assert!(schema.contains(r"^\\s*#?[0-9a-fA-F]{6}\\s*$"), "{schema}");
}

/// `measure_regions` (#24537): anything but a boolean or null is refused the same way by the
/// handler and in strict mode, before the bodies are looked for; true, false and null are good
/// calls, and a reply without the cuts still matches the output schema.
#[test]
fn measure_regions_is_a_boolean() {
    assert_strict_keeps_todays_errors(&[
        ("inspect.compare", json!({"measure_regions": "no"})),
        ("inspect.compare", json!({"measure_regions": 0})),
        ("inspect.compare", json!({"measure_regions": [false]})),
    ]);
    let schema = output_schema_for::<Comparison>();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "B"}));
    for flag in [json!(true), json!(false), Value::Null] {
        let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "B", "measure_regions": flag.clone()}));
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        let measured = r["regions"][0]["measured_by"].as_str();
        assert_eq!(measured, Some(if flag == false { "not measured" } else { "boolean" }), "{flag}: {r}");
    }
}

/// `map` and `clear` (#40207): anything they cannot be is refused the same way by the handler and
/// in strict mode, and the replies with the map, with the map alone and to `clear` match the
/// output schema.
#[test]
fn map_and_clear_are_checked() {
    let maps = [
        json!("on"),
        json!(1),
        json!({"range": [0, 1]}),
        json!({"range_mm": [1, 1]}),
        json!({"range_mm": [0.1, -0.1]}),
        json!({"range_mm": [0, 1, 2]}),
        json!({"range_mm": "0.1"}),
        json!({"within_mm": 0}),
        json!({"within_mm": 1e300}),
        json!({"only": 1}),
    ];
    for map in maps {
        assert_strict_keeps_todays_errors(&[("inspect.compare", json!({"map": map}))]);
    }
    assert_strict_keeps_todays_errors(&[("inspect.compare", json!({"clear": "yes"}))]);
    let schema = output_schema_for::<crate::schema::compare_map::CompareReply>();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "B"}));
    for p in [
        json!({"a": "A", "b": "B", "map": true, "spacing": 2}),
        json!({"a": "A", "b": "B", "map": {"range_mm": [-1, 1], "within_mm": 5, "only": null}, "spacing": 2}),
        json!({"a": "A", "b": "B", "map": {"only": true}, "spacing": 2}),
        json!({"a": "A", "b": "B", "map": false}),
        json!({"clear": true}),
    ] {
        let r = run(&mut s, "inspect.compare", p.clone());
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        assert_eq!(r.get("map").is_some(), p["map"] != false, "{p}: {r}");
    }
}

/// `align` (#39284): what cannot place a body is refused with the same reason whether parameters are
/// checked or not, before the bodies are looked for, and its reply matches the output schema.
#[test]
fn align_is_checked_at_every_level() {
    let good = json!([[0, 0, 0], [40, 0, 0], [0, 20, 0]]);
    let b = |points: Value| json!({"points_a": good, "points_b": points});
    let refused = [
        (json!("auto"), "is not available yet"),
        (json!("three_points"), "must be {points_a, points_b}"),
        (json!(true), "must be {points_a, points_b}"),
        (json!([good, good]), "must be {points_a, points_b}"),
        (json!({"points_a": good, "points_b": good, "scale": 2}), "must be {points_a, points_b}"),
        (json!({"points_a": good}), "`align.points_b` must be three points"),
        (json!({}), "`align.points_a` must be three points"),
        (json!({"points_a": null, "points_b": good}), "`align.points_a` must be three points"),
        (b(json!([[0, 0, 0], [40, 0, 0]])), "(got 2)"),
        (b(json!([[0, 0, 0], [40, 0, 0], [0, 20, 0], [40, 20, 0]])), "(got 4)"),
        (b(json!([[0, 0, 0], [40, 0, 0], [0, 20]])), "each point must be"),
        (b(json!([[0, 0, 0], [40, 0, 0], [0, "20", 0]])), "each point must be"),
        // Not a number is `null` in JSON.
        (b(json!([[0, 0, 0], [40, 0, 0], [0, f64::NAN, 0]])), "each point must be"),
        (b(json!([[0, 0, 0], [40, 0, 0], [0, 1e300, 0]])), "each below 1e9"),
        (b(json!([[0, 0, 0], [40, 0, 0], [0, -1e9, 0]])), "each below 1e9"),
        (b(json!([[0, 0, 0], [40, 0, 0], [20, 0, 0]])), "`align.points_b`: the three points lie on one line"),
        (json!({"points_a": [[0, 0, 0], [1, 1, 1], [2, 2, 2.0001]], "points_b": good}), "`align.points_a`: the three points lie on one line"),
        (b(json!([[5, 5, 5], [5, 5, 5], [0, 20, 0]])), "`align.points_b`: two of the three points are the same"),
        (b(json!([[5, 5, 5], [5, 5, 5], [5, 5, 5]])), "`align.points_b`: two of the three points are the same"),
    ];
    for (align, why) in refused {
        for level in ParamCheck::ALL {
            let mut s = crate::schema::tests::session_at(level);
            for p in [json!({"align": align}), json!({"align": align, "clear": true})] {
                let error = s.execute("inspect.compare", &p).expect_err("refused").to_string();
                assert!(error.contains(why), "{level:?} {p}: {error}");
            }
        }
        assert_strict_keeps_todays_errors(&[("inspect.compare", json!({"align": align}))]);
    }
    assert_strict_keeps_todays_errors(&[
        ("inspect.compare", json!({"align": b(good.clone()), "map": true})),
        ("inspect.compare", json!({"align": b(good.clone()), "map": {"only": true}})),
    ]);
    let schema = output_schema_for::<crate::schema::compare_map::CompareReply>();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 12, "body_name": "B"}));
    // At the largest coordinates it takes, the copy is far away: compared or refused, never a crash.
    let far = json!([[-9e8, 9e8, 0], [9e8, 9e8, 0], [0, -9e8, 9e8]]);
    let _ = s.execute("inspect.compare", &json!({"a": "A", "b": "B", "spacing": 5, "align": b(far)}));
    let objects = json!([{"x": 0, "y": 0, "z": 0}, {"x": 40, "y": 0, "z": 0}, {"x": 0, "y": 20, "z": 0}]);
    for (align, given) in [(b(good.clone()), true), (b(objects), true), (Value::Null, false)] {
        let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "B", "align": align}));
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        assert_eq!(r.get("alignment").is_some(), given, "{r}");
    }
}

/// Two curves in place of the bodies (#40207): a form `a` cannot have is refused the same way by
/// the handler and in strict mode, and the replies match the output schema.
#[test]
fn curves_are_checked() {
    let forms = [
        json!({}),
        json!({"edge": [0, 0]}),
        json!({"edge": [0, 0, 0], "body": 1}),
        json!({"edge": [0, 0, 0], "at": 1}),
        json!({"sketch": "S"}),
        json!({"sketch": "S", "curve": 1}),
        json!({"sketch": [], "curve": "c1"}),
        json!([0, 0, 0]),
    ];
    for form in forms {
        assert_strict_keeps_todays_errors(&[
            ("inspect.compare", json!({"a": form.clone(), "b": "B"})),
            ("inspect.compare", json!({"a": "A", "b": form})),
        ]);
    }
    let schema = output_schema_for::<crate::schema::compare_map::CompareReply>();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "sketch.create3d", json!({"name": "S"}));
    let curve = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 11], [40, 0, 11]]}))["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.find_feature("S").expect("the sketch").id;
    let (edge, line) = (json!({"edge": [20.0, 0.0, 10.0], "body": "A"}), json!({"sketch": sketch, "curve": curve}));
    for p in [
        json!({"a": edge.clone(), "b": line.clone()}),
        json!({"a": line.clone(), "b": edge.clone(), "map": true}),
        json!({"a": edge, "b": line, "map": {"range_mm": [0, 1], "within_mm": 0.5}, "tolerance": 0.1, "spacing": 2}),
    ] {
        let r = run(&mut s, "inspect.compare", p.clone());
        let schema = schema.as_value();
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none() && r["curves"]["measured"].is_object(), "{p}: {r}");
        // What the reply names is what the parameters take.
        assert_eq!((&r["curves"]["a"], &r["curves"]["b"]), (&p["a"], &p["b"]), "{r}");
    }
}

/// `MeasuredBy::Sampled` serializes as `"sampled"` and matches the output schema.
#[test]
fn sampled_measured_by_matches_the_output_schema() {
    let schema = output_schema_for::<super::MeasuredBy>();
    let schema = schema.as_value();
    let sampled = serde_json::to_value(super::MeasuredBy::Sampled).unwrap_or_default();
    assert_eq!(sampled, json!("sampled"));
    assert!(conforms(schema, schema, &sampled), "{sampled} doesn't match {schema}");
}
