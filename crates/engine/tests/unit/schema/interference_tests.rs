use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_derive::json;

use super::{InterferenceParams, InterferenceResult};
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<InterferenceParams>(),
        &["against", "bodies", "budget_s", "envelopes", "exclude_pairs", "ignore_thread_engagement", "limit", "skip_within", "thread_from_drill"],
    );
}

/// #12874: calls that fail today get the same message in strict: `string_list`'s for `bodies`
/// of the wrong shape (`NameList` gives them), the handler's for `budget_s` out of range, and
/// its own for a body the design lacks.
#[test]
fn strict_keeps_todays_errors() {
    let too_many = vec![json!("A"); 10_001];
    assert_strict_keeps_todays_errors(&[
        ("inspect.interference", json!({"envelopes": 1})),
        ("inspect.interference", json!({"ignore_thread_engagement": 1})),
        ("inspect.interference", json!({"bodies": 5})),
        ("inspect.interference", json!({"bodies": {"name": "A"}})),
        ("inspect.interference", json!({"bodies": ["A", 1]})),
        ("inspect.interference", json!({"bodies": too_many})),
        ("inspect.interference", json!({"bodies": ["Nope"]})),
        ("inspect.interference", json!({"against": 5})),
        ("inspect.interference", json!({"against": ["A", 1]})),
        ("inspect.interference", json!({"against": ["Nope"]})),
        ("inspect.interference", json!({"skip_within": "body"})),
        ("inspect.interference", json!({"skip_within": 1})),
        ("inspect.interference", json!({"budget_s": 0})),
        ("inspect.interference", json!({"budget_s": -1})),
        ("inspect.interference", json!({"budget_s": 86401})),
        ("inspect.interference", json!({"budget_s": "60"})),
        ("inspect.interference", json!({"budget_s": true})),
    ]);
}

/// #12874: the contract takes what the input schema allows: each call's check finds no issue
/// exactly when it matches the schema.
#[test]
fn the_check_takes_what_the_schema_allows() {
    let schema = input_schema_for::<InterferenceParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({}), true),
        (json!({"bodies": "C1"}), true),
        (json!({"bodies": ["C1", "C2"]}), true),
        (json!({"bodies": []}), true),
        (json!({"bodies": null, "budget_s": null}), true),
        (json!({"budget_s": 0.5}), true),
        (json!({"budget_s": 86400}), true),
        (json!({"against": "C2"}), true),
        (json!({"bodies": ["C1"], "against": ["C2", "C3"]}), true),
        (json!({"against": null, "skip_within": null}), true),
        (json!({"skip_within": "occurrence"}), true),
        (json!({"skip_within": "component"}), true),
        (json!({"bodies": 5}), false),
        (json!({"against": 5}), false),
        (json!({"against": ["C1", 1]}), false),
        (json!({"skip_within": "body"}), false),
        (json!({"skip_within": true}), false),
        (json!({"bodies": ["C1", 1]}), false),
        (json!({"budget_s": 0}), false),
        (json!({"budget_s": 86401}), false),
        (json!({"budget_s": "60"}), false),
    ] {
        let issues = crate::schema::issues("inspect.interference", &p);
        assert_eq!(issues.is_empty(), takes, "{p}: {issues:?}");
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// The keys of an object.
fn keys(v: &Value) -> BTreeSet<&str> {
    v.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).collect()
}

/// #12874: Interference replies as its output schema says, in Warn without warnings, with the
/// keys it gave before: on two cylinders that overlap and one apart, checked together and in
/// pairs, with a time budget given.
#[test]
fn interference_replies_with_its_schema() {
    let mut s = crate::session();
    for p in [
        json!({"radius": 5, "height": 10, "base": [0, 0, 0], "body_name": "C1"}),
        json!({"radius": 5, "height": 10, "base": [7, 0, 0], "operation": "new", "body_name": "C2"}),
        json!({"radius": 5, "height": 10, "base": [40, 0, 0], "operation": "new", "body_name": "Far"}),
    ] {
        s.execute("solid.cylinder", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    }
    s.param_check = ParamCheck::Warn;
    let schema = output_schema_for::<InterferenceResult>();
    let schema = schema.as_value();
    let reply_keys = BTreeSet::from([
        "interferences",
        "count",
        "checked",
        "unchecked",
        "truncated",
        "skipped_pairs",
        "pairs_candidate",
        "pairs_cleared",
        "pairs_intersected",
        "pairs_below_threshold",
        "pairs_not_checked",
        "pairs_excluded",
        "budget_s",
        "budget_exceeded",
        "threads",
        "boolean_ms",
        "tessellate_ms",
        "slowest",
        "ms",
    ]);
    for p in [json!({}), json!({"bodies": ["C1", "C2"], "budget_s": 60}), json!({"bodies": ["C1", "Far"]})] {
        let r = s.execute("inspect.interference", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{p}: {r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        assert_eq!(keys(&r), reply_keys, "{p}: {r}");
    }
    // One body and no `against` makes no pair: the reply says so, and still conforms to its schema.
    let alone = s.execute("inspect.interference", &json!({"bodies": "C1"})).unwrap_or_default();
    assert!(conforms(schema, schema, &alone), "{alone} doesn't match {schema}");
    let mut with_note = reply_keys.clone();
    with_note.insert("note");
    assert_eq!(keys(&alone), with_note, "{alone}");
    // With `against` and `skip_within`: the same reply, with the same keys.
    for p in [json!({"bodies": ["C1"], "against": ["C2"]}), json!({"against": "C2", "skip_within": "component"})] {
        let r = s.execute("inspect.interference", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{p}: {r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        assert_eq!(keys(&r), reply_keys, "{p}: {r}");
    }
    let r = s.execute("inspect.interference", &json!({"bodies": ["C1", "C2"]})).unwrap_or_default();
    let hit = &r["interferences"][0];
    assert_eq!((&r["count"], &hit["a"], &hit["b"]), (&json!(1), &json!("C1"), &json!("C2")), "{r}");
    // Each hit also says whether the overlap is meant to be there: nothing here combines or
    // declares the two cylinders, so theirs is not.
    assert_eq!(keys(hit), BTreeSet::from(["a", "a_part", "b", "b_part", "volume_mm3", "area_mm2", "bbox", "center", "intent"]), "{r}");
    assert_eq!(hit["intent"], "unintended", "{r}");
    assert!(hit["volume_mm3"].as_f64().is_some_and(|v| v > 0.0) && keys(&hit["bbox"]) == BTreeSet::from(["min", "max"]), "{r}");
    let slowest = &r["slowest"][0];
    assert_eq!(keys(slowest), BTreeSet::from(["a", "b", "ms", "boolean_ms", "tessellate_ms"]), "{r}");
}

/// `limit` lists only the largest overlaps, and says what it leaves out: three cylinders in a row
/// overlap in two pairs, a big one and a small one. Without `limit` the reply is as it was.
#[test]
fn limit_lists_the_largest_overlaps_and_counts_the_rest() {
    let mut s = crate::session();
    for (name, x) in [("C1", 0), ("C2", 7), ("C3", 16)] {
        let p = json!({"radius": 5, "height": 10, "base": [x, 0, 0], "operation": "new", "body_name": name});
        s.execute("solid.cylinder", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    }
    s.param_check = ParamCheck::Warn;
    let all = s.execute("inspect.interference", &json!({})).unwrap();
    assert_eq!(all["count"], 2, "{all}");
    assert!(all.get("omitted").is_none() && all.get("total_volume_mm3").is_none(), "{all}");
    let volume = |r: &Value, i: usize| r["interferences"][i]["volume_mm3"].as_f64().unwrap();
    let (big, small) = if volume(&all, 0) >= volume(&all, 1) { (volume(&all, 0), volume(&all, 1)) } else { (volume(&all, 1), volume(&all, 0)) };
    assert!(big > small * 2.0, "{all}");
    // `null` is no limit.
    assert_eq!(s.execute("inspect.interference", &json!({"limit": null})).unwrap()["interferences"], all["interferences"]);

    let one = s.execute("inspect.interference", &json!({"limit": 1})).unwrap();
    assert_eq!(one["interferences"].as_array().map(Vec::len), Some(1), "{one}");
    assert!((volume(&one, 0) - big).abs() < 1e-9, "the largest is the one listed: {one}");
    assert_eq!((&one["count"], &one["omitted"]), (&json!(2), &json!(1)), "{one}");
    assert!((one["total_volume_mm3"].as_f64().unwrap() - (big + small)).abs() < 1e-6, "{one}");

    let none = s.execute("inspect.interference", &json!({"limit": 0})).unwrap();
    assert_eq!(none["interferences"], json!([]), "{none}");
    assert_eq!((&none["count"], &none["omitted"]), (&json!(2), &json!(2)), "{none}");

    let many = s.execute("inspect.interference", &json!({"limit": 50})).unwrap();
    assert_eq!(many["interferences"].as_array().map(Vec::len), Some(2), "{many}");
    assert_eq!(many["omitted"], 0, "{many}");
    assert!(volume(&many, 0) >= volume(&many, 1), "largest first: {many}");

    for bad in [json!({"limit": -1}), json!({"limit": 1.5}), json!({"limit": "2"}), json!({"limit": true})] {
        assert!(s.execute("inspect.interference", &bad).is_err(), "{bad}");
    }
}
