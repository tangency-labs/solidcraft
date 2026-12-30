//! #44913: a copy or a piece of a body has the plastic rule of that body, so a boss on it gets the same draft. A copy
//! of a design saved before keeps the rule its bosses were built with.

use super::*;

/// The rule `Steep` with 5 degrees of draft, and `Straight` with none, which is the active one.
fn rules(s: &mut Session) {
    run(s, "plastic.manage_rules", json!({"name": "Steep", "draft": "5 deg", "thickness": 2}));
    run(s, "plastic.manage_rules", json!({"name": "Straight", "draft": "0 deg", "thickness": 2, "active": true}));
}

/// A plate 60 x 40 x 5 mm at `x`.
fn plate(s: &mut Session, body: &str, x: i32) {
    let params =
        json!({"length": 60, "width": 40, "height": 5, "corner": [x, 0, 0], "body_name": body, "operation": "new", "name": format!("{body} plate")});
    run(s, "solid.box", params);
}

/// The plate `A` with the rule `Steep`, and `N` without one.
fn plates() -> Session {
    let mut s = Session::default();
    rules(&mut s);
    plate(&mut s, "A", 0);
    plate(&mut s, "N", 500);
    run(&mut s, "plastic.assign_rule", json!({"bodies": ["A"], "rule": "Steep"}));
    s
}

fn rule_of(s: &Session, body: &str) -> Option<String> {
    s.doc.plastic.assigned.get(body).cloned()
}

fn volumes(s: &Session) -> Vec<(String, f64)> {
    let state = s.model.state();
    state.bodies.iter().map(|b| (b.name.clone(), (b.measure().unwrap().volume * 100.0).round() / 100.0)).collect()
}

fn names(s: &Session) -> std::collections::BTreeSet<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

/// A pattern of `picks` along Y, `count` in a row.
fn row(s: &mut Session, picks: Value, count: Value) {
    let mut params = json!({"dir1": [0, 1, 0], "count1": count, "spacing1": 100, "name": "Row"});
    params.as_object_mut().unwrap().extend(picks.as_object().unwrap().clone());
    run(s, "solid.pattern.rectangular", params);
}

/// Every way to copy a body or to part one: what is made of `A` has its rule, what is made of `N` has none.
#[test]
fn copies_and_pieces_have_the_plastic_rule_of_their_body() {
    type Make = fn(&mut Session, &str);
    let ways: [(&str, Make); 11] = [
        ("pattern of bodies", |s, b| row(s, json!({"bodies": [b]}), json!(2))),
        ("pattern of features", |s, b| row(s, json!({"features": [format!("{b} plate")]}), json!(2))),
        ("joined pattern, apart", |s, b| row(s, json!({"bodies": [b], "join": true}), json!(2))),
        ("mirror of bodies", |s, b| {
            run(s, "solid.mirror", json!({"bodies": [b], "plane": {"origin": [0, 70, 0], "normal": [0, 1, 0]}}));
        }),
        ("mirror of features", |s, b| {
            run(s, "solid.mirror", json!({"features": [format!("{b} plate")], "plane": {"origin": [0, 70, 0], "normal": [0, 1, 0]}}));
        }),
        ("Move with Copy", |s, b| {
            run(s, "solid.move", json!({"bodies": [b], "translate": [0, 100, 0], "copy": true}));
        }),
        ("Copy Bodies", |s, b| {
            run(s, "component.copy_bodies", json!({"bodies": [b]}));
        }),
        ("paste", |s, b| {
            run(s, "timeline.copy", json!({"features": [format!("{b} plate")]}));
            run(s, "timeline.paste", json!({"translate": [0, 100, 0]}));
        }),
        ("Split Body", |s, b| {
            let x = if b == "A" { 40 } else { 540 };
            run(s, "solid.split_body", json!({"body": b, "plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}}));
        }),
        ("a cut in two", |s, b| {
            let x = if b == "A" { 40 } else { 540 };
            run(s, "solid.box", json!({"length": 2, "width": 60, "height": 30, "corner": [x, -10, -10], "operation": "cut", "targets": [b]}));
        }),
        ("a join that leaves a piece", |s, b| {
            let x = if b == "A" { 60 } else { 560 };
            run(s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [x, 40, 0], "operation": "join", "targets": [b]}));
        }),
    ];
    for (way, make) in ways {
        for (body, rule) in [("A", Some("Steep")), ("N", None)] {
            let mut s = plates();
            let before = names(&s);
            make(&mut s, body);
            let made: Vec<String> = names(&s).difference(&before).cloned().collect();
            assert_eq!(made.len(), 1, "{way} of {body}: {made:?}");
            assert_eq!(rule_of(&s, &made[0]).as_deref(), rule, "{way} of {body}, {}", made[0]);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(rule_of(&s, &made[0]), None, "{way} of {body}, undone");
        }
    }

    // An opposite-hand part.
    let mut s = Session::default();
    rules(&mut s);
    run(&mut s, "component.create", json!({"name": "Part", "activate": true}));
    plate(&mut s, "A", 0);
    run(&mut s, "plastic.assign_rule", json!({"bodies": ["A"], "rule": "Steep"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.mirror", json!({"components": ["Part:1"], "plane": "XZ", "as": "opposite_hand"}));
    assert_eq!(s.doc.plastic.assigned.values().filter(|rule| *rule == "Steep").count(), 2, "{:?}", s.doc.plastic.assigned);
}

/// The bosses of the issue: 10 mm across and 12 mm high, 758.43 mm³ with 5 degrees of draft and 942.48 mm³ without.
#[test]
fn a_boss_on_a_copy_has_the_draft_of_the_original() {
    let mut s = plates();
    row(&mut s, json!({"bodies": ["A"]}), json!(2));
    run(&mut s, "solid.split_body", json!({"body": "A", "plane": {"origin": [40, 0, 0], "normal": [1, 0, 0]}}));
    for (body, at) in [("A", [20, 20, 5]), ("A (1)", [50, 20, 5]), ("A (2)", [30, 120, 5]), ("N", [530, 20, 5])] {
        let before = volumes(&s);
        run(&mut s, "plastic.boss", json!({"position": at, "diameter": 10, "height": 12, "body": body}));
        let of = |all: &[(String, f64)]| all.iter().find(|(name, _)| name == body).unwrap().1;
        let want = if body == "N" { 942.48 } else { 758.43 };
        assert!((of(&volumes(&s)) - of(&before) - want).abs() < 0.02, "{body}: {before:?}, {:?}", volumes(&s));
    }
}

/// A rule given to a copy later, or taken off it, is the copy's own through edits of the pattern. A new copy takes the
/// rule of the body, and a copy of another body that one's. A deleted rule goes from the copies too.
#[test]
fn a_copy_keeps_its_own_plastic_rule() {
    let mut s = plates();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    row(&mut s, json!({"bodies": ["A"]}), json!("n"));
    run(&mut s, "plastic.manage_rules", json!({"name": "Own", "draft": "1 deg", "thickness": 2}));
    run(&mut s, "plastic.assign_rule", json!({"bodies": ["A (2)"], "rule": "Own"}));
    run(&mut s, "plastic.assign_rule", json!({"bodies": ["A (3)"], "rule": ""}));
    let has = |s: &Session, what: &str| {
        assert_eq!((rule_of(s, "A (2)").as_deref(), rule_of(s, "A (3)")), (Some("Own"), None), "{what}");
    };
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.spacing1": 90}}));
    has(&s, "another spacing");
    let redefined = |bodies: Value| {
        let params = json!({"bodies": bodies, "dir1": [0, 1, 0], "count1": "n", "spacing1": 80});
        json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": params})
    };
    run(&mut s, "timeline.redefine", redefined(json!(["A"])));
    has(&s, "redefined");
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "4"}));
    has(&s, "one more");
    assert_eq!(rule_of(&s, "A (4)").as_deref(), Some("Steep"), "the new copy");

    // So does a piece whose rule was taken off, when the split is redefined.
    run(&mut s, "solid.split_body", json!({"body": "A", "plane": {"origin": [40, 0, 0], "normal": [1, 0, 0]}, "name": "Halves"}));
    assert_eq!(rule_of(&s, "A (1)").as_deref(), Some("Steep"));
    run(&mut s, "plastic.assign_rule", json!({"bodies": ["A (1)"], "rule": ""}));
    let halves = json!({"body": "A", "plane": {"origin": [42, 0, 0], "normal": [1, 0, 0]}});
    run(&mut s, "timeline.redefine", json!({"feature": "Halves", "command": "solid.split_body", "params": halves}));
    assert_eq!(rule_of(&s, "A (1)"), None, "the piece");

    run(&mut s, "plastic.manage_rules", json!({"name": "Steep", "delete": true}));
    assert_eq!((rule_of(&s, "A"), rule_of(&s, "A (4)")), (None, None));
    has(&s, "Steep deleted");
}

/// Saved by 0.77.0: `A` and `E` have the rule `Steep`. A boss without draft stands on a copy of `A`, picked by name, and
/// one on the piece Split Body left of `E`, that names no body. They stay as they are through opening, Compute All and
/// edits. Only a copy that is new takes the rule.
#[test]
fn bosses_on_copies_of_a_saved_design_keep_their_draft() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plastic-copies-0.77.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("A", 12758.43), ("E", 8000.0), ("A (2)", 12942.48), ("E (1)", 4942.48)];
    let holds = |s: &Session, what: &str| {
        let found = volumes(s);
        for (name, volume) in saved {
            assert!(found.iter().any(|(n, v)| n == name && (v - volume).abs() < 0.02), "{what}, {name}: {found:?}");
        }
        assert_eq!((rule_of(s, "A (2)"), rule_of(s, "E (1)")), (None, None), "{what}");
    };
    holds(&s, "opened");
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&s, "computed");
    let row = json!({"bodies": ["A"], "dir1": [0, 1, 0], "count1": "n", "spacing1": 100});
    run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row}));
    holds(&s, "pattern redefined");
    let halves = json!({"body": "E", "plane": {"origin": [340, 0, 0], "normal": [1, 0, 0]}});
    run(&mut s, "timeline.redefine", json!({"feature": "Halves", "command": "solid.split_body", "params": halves}));
    holds(&s, "split redefined");
    for suppressed in [true, false] {
        run(&mut s, "timeline.suppress", json!({"feature": "A plate", "suppressed": suppressed}));
    }
    holds(&s, "switched off and on");
    for count in ["1", "3"] {
        run(&mut s, "parameters.change", json!({"name": "n", "expression": count}));
    }
    holds(&s, "three in a row");
    assert_eq!(rule_of(&s, "A (3)").as_deref(), Some("Steep"), "the new copy");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    holds(&reopened, "saved again");
}
