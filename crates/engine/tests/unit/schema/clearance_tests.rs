use serde_json::Value;
use solidcraft_derive::json;

use super::{Clearance, ClearanceParams};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<ClearanceParams>(),
        &[
            "against",
            "bodies",
            "clearance",
            "envelopes",
            "ignore_thread_engagement",
            "min_volume",
            "nearest",
            "pairs",
            "review",
            "skip_within",
            "tolerance",
        ],
    );
}

/// The handler reads the numbers and `skip_within` before the bodies, so each of these fails
/// the same way on a design with no bodies.
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("inspect.clearance", json!({"envelopes": "yes"})),
        ("inspect.clearance", json!({"ignore_thread_engagement": "yes"})),
        ("inspect.clearance", json!({"review": "yes"})),
        ("inspect.clearance", json!({"min_volume": -1})),
        ("inspect.clearance", json!({"min_volume": "x"})),
        ("inspect.clearance", json!({"min_volume": 2e9})),
        ("inspect.clearance", json!({"clearance": 2e6})),
        ("inspect.clearance", json!({"tolerance": 2})),
        ("inspect.clearance", json!({"nearest": 1001})),
        ("inspect.clearance", json!({"skip_within": "x"})),
        ("inspect.clearance", json!({"skip_within": 5})),
        ("inspect.clearance", json!({"bodies": ["Nope"]})),
        ("inspect.clearance", json!({"against": "Nope"})),
    ]);
}

/// #11051: a clearance check replies as its output schema says, in Warn without warnings for
/// good calls and with them for a misspelt key: two overlapping boxes and a third 2 mm away,
/// checked with every key, and with `against` alone.
#[test]
fn a_clearance_check_replies_with_its_schema() {
    let schema = output_schema_for::<Clearance>();
    let matches = |r: &Value, warned: bool| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert_eq!(r.get("param_warnings").is_some(), warned, "{r}");
    };
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 5, 5], "body_name": "B", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [12, -20, 0], "body_name": "C", "operation": "new"}));
    let r = run(&mut s, "inspect.clearance", json!({}));
    matches(&r, false);
    assert_eq!(r["overlaps"].as_array().map(Vec::len), Some(1), "{r}");
    let r = run(
        &mut s,
        "inspect.clearance",
        json!({"bodies": ["A", "B"], "against": "C", "min_volume": 0.01, "clearance": 30, "tolerance": 1e-6, "nearest": 2, "skip_within": "occurrence"}),
    );
    matches(&r, false);
    assert!(r["near"].as_array().is_some_and(|n| !n.is_empty()) && r["nearest"]["A"].is_array(), "{r}");
    matches(&run(&mut s, "inspect.clearance", json!({"against": ["A"], "skip_within": null})), false);
    matches(&run(&mut s, "inspect.clearance", json!({"clearence": 3})), true);
}

/// #39281: a review replies as the schemas say, with every kind of row in it: a changed, an
/// accepted and a new pair, one that is fixed and one that is not checked.
#[test]
fn a_clash_review_replies_with_its_schemas() {
    use crate::schema::clash_review::{ClashReviewList, ClashReviewSaved, ClashReviewSet};
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let cube = |s: &mut Session, name: &str, x: f64| {
        let p = json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 5], "body_name": name, "name": format!("{name} box"), "operation": "new"});
        run(s, "solid.box", p);
    };
    run(&mut s, "solid.box", json!({"length": 100, "width": 10, "height": 10, "body_name": "Plate"}));
    for (name, x) in [("A", 0.0), ("B", 15.0), ("C", 30.0), ("D", 45.0)] {
        cube(&mut s, name, x);
    }
    let matches = |schema: &schemars::Schema, r: &Value| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
    };
    for (body, state) in [("A", "accepted"), ("B", "to_fix")] {
        let set = run(&mut s, "assembly.clash_review.set", json!({"a": body, "b": "Plate", "state": state, "reason": "why"}));
        matches(&output_schema_for::<ClashReviewSet>(), &set);
    }
    let settings = json!({"clearance": 0.5, "min_volume": 0.01, "tolerance": 1e-6, "skip_within": "occurrence", "envelopes": false, "ignore_thread_engagement": true});
    matches(&output_schema_for::<ClashReviewSaved>(), &run(&mut s, "assembly.clash_review.save_check", settings));
    matches(&output_schema_for::<ClashReviewList>(), &run(&mut s, "assembly.clash_review.list", json!({})));
    run(&mut s, "solid.move", json!({"bodies": ["B"], "translate": [3, 0, 0]}));
    run(&mut s, "solid.move", json!({"bodies": ["C"], "translate": [0, 0, 50]}));
    run(&mut s, "timeline.suppress", json!({"feature": "D box", "suppressed": true}));
    cube(&mut s, "E", 60.0);
    let r = run(&mut s, "inspect.clearance", json!({"review": true}));
    matches(&output_schema_for::<Clearance>(), &r);
    let counts = json!({"new": 1, "changed": 1, "open": 0, "to_fix": 0, "accepted": 1, "fixed": 1, "not_checked": 1});
    assert_eq!(r["review"]["counts"], counts, "{r}");
}

/// #22050: unchecked entries with optional non-boolean `distance_mm` and mesh-derived `exact: false`
/// match the `inspect.clearance` output schema.
#[test]
fn unchecked_distance_and_exact_conform_to_output_schema() {
    use super::Unchecked;

    let schema = output_schema_for::<Clearance>();
    let schema = schema.as_value();
    let reply = Clearance {
        overlaps: Vec::new(),
        near: Vec::new(),
        intended: Vec::new(),
        thread_engagements: Vec::new(),
        thread_hand_mismatches: Vec::new(),
        nearest: Default::default(),
        unchecked: vec![
            Unchecked { a: "A".into(), b: Some("B".into()), reason: "relate".into(), distance_mm: Some(0.0), exact: None },
            Unchecked { a: "C".into(), b: Some("D".into()), reason: "gaps".into(), distance_mm: Some(0.25), exact: Some(false) },
            Unchecked { a: "Mesh".into(), b: None, reason: "mesh body: not checked".into(), distance_mm: None, exact: None },
        ],
        unchecked_count: 3,
        bodies: 4,
        pairs_checked: 2,
        pairs_reused: 0,
        pairs_pruned: 0,
        pairs_tested: 0,
        truncated: false,
        ms: 1.0,
        elapsed_ms: 1.0,
        note: None,
        review: None,
        param_warnings: Vec::new(),
    };
    let v = serde_json::to_value(&reply).unwrap();
    assert!(conforms(schema, schema, &v), "{v} doesn't match {schema}");
}

/// #26389: one body and no `against` makes no pair; the reply says so rather than looking clear.
#[test]
fn one_body_alone_says_nothing_was_checked() {
    let mut s = crate::session();
    for (name, corner) in [("A", [0, 0, 0]), ("B", [15, 0, 0])] {
        let p = serde_json::json!({"length":10,"width":10,"height":10,"corner":corner,"operation":"new_body","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let mut check = |p: serde_json::Value| s.execute("inspect.clearance", &p).unwrap();
    let alone = check(serde_json::json!({"bodies": ["A"], "clearance": 10}));
    assert_eq!(alone["pairs_checked"], 0, "{alone}");
    assert!(alone["note"].as_str().is_some_and(|n| n.contains("nothing was checked")), "{alone}");
    for paired in [
        serde_json::json!({"bodies": ["A", "B"], "clearance": 10}),
        serde_json::json!({"bodies": ["A"], "against": "B", "clearance": 10}),
        serde_json::json!({}),
    ] {
        let r = check(paired);
        assert!(r.get("note").is_none(), "{r}");
    }
}

/// A call that leaves no pair to check, for a reason other than one body in `bodies`, says so as
/// well: an empty `bodies` list, or a design of one body, must not read as "clear" either.
#[test]
fn a_call_with_no_pair_says_nothing_was_checked() {
    let mut s = crate::session();
    let p = serde_json::json!({"length":10,"width":10,"height":10,"corner":[0, 0, 0],"operation":"new_body","body_name":"A"});
    s.execute("solid.box", &p).unwrap();
    let mut check = |p: serde_json::Value| s.execute("inspect.clearance", &p).unwrap();
    for none in [serde_json::json!({}), serde_json::json!({"bodies": []}), serde_json::json!({"against": []})] {
        let r = check(none);
        assert_eq!(r["pairs_checked"], 0, "{r}");
        assert!(r["note"].as_str().is_some_and(|n| n.contains("nothing was checked")), "{r}");
    }
    let p = serde_json::json!({"length":10,"width":10,"height":10,"corner":[15, 0, 0],"operation":"new_body","body_name":"B"});
    s.execute("solid.box", &p).unwrap();
    let mut check = |p: serde_json::Value| s.execute("inspect.clearance", &p).unwrap();
    // `bodies: []` still makes no pair beside two bodies; a full call does.
    let r = check(serde_json::json!({"bodies": []}));
    assert!(r["note"].as_str().is_some_and(|n| n.contains("nothing was checked")), "{r}");
    let r = check(serde_json::json!({}));
    assert!(r.get("note").is_none(), "{r}");
}
