//! #41595, #41596, #41001: a feature that is suppressed, fails or is past the history marker keeps the names of
//! its bodies. Bodies made meanwhile are numbered past them, so what was done to a body stays on it.

use std::collections::BTreeMap;

use super::*;

/// Each body by name: its centroid and its material.
type Bodies = BTreeMap<String, ([f64; 3], String)>;

fn bodies(s: &Session) -> Bodies {
    let state = s.model.state();
    let of = |b: &solidcraft_doc::ModelBody| {
        let c = b.measure().unwrap().centroid;
        (b.name.clone(), ([c.x, c.y, c.z].map(|x| (x * 1e3).round() / 1e3), s.doc.body_material(&b.name)))
    };
    state.bodies.iter().map(of).collect()
}

fn builds(s: &Session, what: &str) {
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{what}: {failed:?}");
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    fresh.refresh();
    assert_eq!(bodies(&fresh), bodies(s), "{what}, built afresh");
}

fn peg(s: &mut Session, name: &str, body: &str, length: i32, x: i32) {
    run(s, "solid.box", json!({"length": length, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body, "name": name}));
}

fn copy(s: &mut Session, body: &str, name: &str, y: i32) {
    run(s, "solid.move", json!({"bodies": [body], "translate": [0, y, 0], "copy": true, "name": name}));
}

fn steel(s: &mut Session, body: &str) {
    run(s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
}

fn suppress(s: &mut Session, features: &[&str], suppressed: bool) {
    run(s, "timeline.suppress", json!({"features": features, "suppressed": suppressed}));
}

/// `First` makes a second body, which is Steel and lifted 50 mm. While it is out of the model, each kind of
/// feature makes bodies that would take its name. Back, it is the one that is Steel and lifted, and it alone.
#[test]
fn bodies_made_while_another_is_out_of_the_model_leave_it_its_name() {
    type Make = fn(&mut Session, bool);
    let first_copy: Make = |s, _| copy(s, "Peg", "First", 20);
    let split = |s: &mut Session, name: &str, x: i32| {
        run(s, "solid.split_body", json!({"body": "Peg", "plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}, "name": name}));
    };
    let cut = |s: &mut Session, name: &str, x: i32| {
        let slot = json!({"length": 1, "width": 30, "height": 30, "corner": [x, -10, -10], "operation": "cut", "targets": ["Peg"], "name": name});
        run(s, "solid.box", slot);
    };
    let of_peg = |s: &mut Session, command: &str, more: Value| {
        let mut params = json!({"name": "New"});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(s, command, params);
    };
    let row = |picks: Value| {
        let mut params = json!({"dir1": [1, 0, 0], "count1": 3, "spacing1": 20});
        params.as_object_mut().unwrap().extend(picks.as_object().unwrap().clone());
        params
    };
    let (split_first, cut_first) = (|s: &mut Session, _: bool| split(s, "First", 8), |s: &mut Session, _: bool| cut(s, "First", 12));
    let copied: Make = |s, _| copy(s, "Peg", "New", 40);
    let mirrored = |s: &mut Session, _: bool| of_peg(s, "solid.mirror", json!({"bodies": ["Peg"], "plane": "YZ"}));
    let bodies_in_a_row = |s: &mut Session, _: bool| of_peg(s, "solid.pattern.rectangular", row(json!({"bodies": ["Peg"]})));
    let feature_in_a_row = |s: &mut Session, _: bool| of_peg(s, "solid.pattern.rectangular", row(json!({"features": ["Peg"]})));
    let body_copied: Make = |s, _| _ = run(s, "component.copy_bodies", json!({"bodies": ["Peg"]}));
    let pasted: Make = |s, _| {
        run(s, "timeline.copy", json!({"features": ["Peg"]}));
        run(s, "timeline.paste", json!({"translate": [0, 40, 0]}));
    };
    // Where `First` comes after it, it splits what `New` leaves of `Peg`.
    let split_again = |s: &mut Session, rolled: bool| split(s, "New", if rolled { 2 } else { 9 });
    let cut_again = |s: &mut Session, _: bool| cut(s, "New", 5);
    // What makes the second body and what makes the new ones; the length of `Peg`; the second body's name and
    // its x, where the history was rolled back and where it was suppressed; and how many bodies there are.
    type Case<'a> = (&'a str, &'a dyn Fn(&mut Session, bool), &'a dyn Fn(&mut Session, bool), i32, &'a str, [f64; 2], usize);
    let cases: [Case; 8] = [
        ("copy", &first_copy, &copied, 10, "Peg (2)", [5.0, 5.0], 3),
        ("mirror", &first_copy, &mirrored, 10, "Peg (2)", [5.0, 5.0], 3),
        ("pattern of bodies", &first_copy, &bodies_in_a_row, 10, "Peg (2)", [5.0, 5.0], 4),
        ("pattern of features", &first_copy, &feature_in_a_row, 10, "Peg (2)", [5.0, 5.0], 4),
        ("Copy Bodies", &first_copy, &body_copied, 10, "Peg (2)", [5.0, 5.0], 3),
        ("paste", &first_copy, &pasted, 10, "Peg (2)", [5.0, 5.0], 3),
        ("split", &split_first, &split_again, 10, "Peg (1)", [5.0, 4.0], 3),
        ("cut", &cut_first, &cut_again, 20, "Peg (1)", [16.5, 16.5], 3),
    ];
    for (kind, first, new, length, body, x, count) in cases {
        for (rolled, x) in [(true, x[0]), (false, x[1])] {
            let what = format!("{kind}, {}", if rolled { "rolled back" } else { "suppressed" });
            let mut s = Session::default();
            peg(&mut s, "Peg", "Peg", length, 0);
            first(&mut s, rolled);
            steel(&mut s, body);
            run(&mut s, "solid.move", json!({"bodies": [body], "translate": [0, 0, 50], "name": "Lift"}));
            if rolled {
                run(&mut s, "timeline.roll_to", json!({"position": 1}));
            } else {
                suppress(&mut s, &["First", "Lift"], true);
            }
            let (before, steps) = (bodies(&s), s.undo.len());
            new(&mut s, rolled);
            for _ in steps..s.undo.len() {
                run(&mut s, "edit.undo", json!({}));
            }
            assert_eq!(bodies(&s), before, "{what}: undone");
            new(&mut s, rolled);
            assert!(!bodies(&s).contains_key(body), "{what}: the name is held: {:?}", bodies(&s));
            if rolled {
                run(&mut s, "timeline.roll_to", json!({"position": "end"}));
            } else {
                suppress(&mut s, &["First", "Lift"], false);
            }
            builds(&s, &what);
            let all = bodies(&s);
            assert_eq!(all.len(), count, "{what}: {all:?}");
            for (name, (at, material)) in &all {
                assert_eq!((name == body, name == body), (at[2] > 50.0, material == "Steel"), "{what}: {name} in {all:?}");
            }
            assert!((all[body].0[0] - x).abs() < 1e-3, "{what}: {body} is the one it was: {all:?}");
        }
    }
}

/// The new bodies keep their order past the name, and a feature that fails holds its names too.
#[test]
fn new_bodies_are_numbered_in_order_past_the_names_of_a_failing_feature() {
    let mut s = Session::default();
    peg(&mut s, "Aside", "Aside", 10, 60);
    peg(&mut s, "Peg", "Peg", 10, 0);
    run(&mut s, "solid.move", json!({"bodies": ["Aside"], "translate": [0, 20, 0], "copy": true, "name": "First", "body_name": "Peg (2)"}));
    steel(&mut s, "Peg (2)");
    suppress(&mut s, &["Aside"], true);
    assert!(s.model.results[2].error.is_some(), "First has nothing to copy");
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Peg"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    assert_eq!(bodies(&s).into_keys().collect::<Vec<_>>(), ["Peg", "Peg (3)", "Peg (4)"]);
    suppress(&mut s, &["Aside"], false);
    builds(&s, "First builds again");
    assert_eq!(bodies(&s)["Peg (2)"], ([65.0, 25.0, 5.0], "Steel".to_string()));
}

/// A pattern whose count grows while the name of its next copy is held, by a parameter and by an edit.
#[test]
fn a_growing_pattern_leaves_a_suppressed_body_its_name() {
    for by_parameter in [true, false] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "k", "expression": "2", "unit": ""}));
        peg(&mut s, "Peg", "Peg", 10, 0);
        let count = if by_parameter { json!("k") } else { json!(2) };
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Peg"], "dir1": [1, 0, 0], "count1": count, "spacing1": 20, "name": "Row"}));
        copy(&mut s, "Peg", "First", 20);
        steel(&mut s, "Peg (3)");
        suppress(&mut s, &["First"], true);
        if by_parameter {
            run(&mut s, "parameters.change", json!({"name": "k", "expression": "3"}));
        } else {
            run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": 3}}));
        }
        suppress(&mut s, &["First"], false);
        builds(&s, "grown");
        let all = bodies(&s);
        let steel: Vec<_> = all.iter().filter(|(_, (_, material))| material == "Steel").map(|(name, (at, _))| (name.as_str(), *at)).collect();
        assert_eq!((all.len(), steel), (4, vec![("Peg (3)", [5.0, 25.0, 5.0])]), "by parameter: {by_parameter}, {all:?}");
    }
}

/// One parameter grows two patterns, and the name each new copy would get is held: they get two names, each
/// numbered on, and the bodies out of the model come back as they were.
#[test]
fn two_patterns_growing_together_get_different_names() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "2", "unit": ""}));
    peg(&mut s, "Peg", "Peg", 10, 0);
    let row = |s: &mut Session, name: &str, spacing: i32| {
        run(s, "solid.pattern.rectangular", json!({"bodies": ["Peg"], "dir1": [1, 0, 0], "count1": "k", "spacing1": spacing, "name": name}));
    };
    row(&mut s, "Right", 20);
    copy(&mut s, "Peg", "First", 20);
    row(&mut s, "Left", -20);
    copy(&mut s, "Peg", "Second", 40);
    steel(&mut s, "Peg (3)");
    steel(&mut s, "Peg (5)");
    suppress(&mut s, &["First", "Second"], true);
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "3"}));
    suppress(&mut s, &["First", "Second"], false);
    builds(&s, "both grown");
    let all = bodies(&s);
    let at: BTreeMap<_, _> = all.iter().map(|(name, (at, material))| (name.as_str(), (at[0], at[1], material == "Steel"))).collect();
    let want = [
        ("Peg", (5.0, 5.0, false)),
        ("Peg (2)", (25.0, 5.0, false)),
        ("Peg (3)", (5.0, 25.0, true)),
        ("Peg (4)", (-15.0, 5.0, false)),
        ("Peg (5)", (5.0, 45.0, true)),
        ("Peg (6)", (45.0, 5.0, false)),
        ("Peg (7)", (-35.0, 5.0, false)),
    ];
    assert_eq!(at, BTreeMap::from(want));
}

/// Only new names change: one stored before stays, even where two features have the same one, as designs saved
/// by an earlier version can; so does one the user asked for, and those of a feature that is edited.
#[test]
fn names_stored_or_asked_for_stay() {
    let mut s = Session::default();
    peg(&mut s, "Peg", "Peg", 10, 0);
    copy(&mut s, "Peg", "First", 20);
    suppress(&mut s, &["First"], true);
    copy(&mut s, "Peg", "New", 40);
    let id = s.doc.features[2].id;
    s.doc_mut().feature_mut(id).unwrap().body_names = vec!["Peg (2)".into()];
    s.refresh();
    let saved = s.doc.features.clone();
    peg(&mut s, "Aside", "Aside", 10, 60);
    assert_eq!(s.doc.features[..3], saved[..], "another command leaves the names of an older design as they are");

    let mut s = Session::default();
    peg(&mut s, "Peg", "Peg", 10, 0);
    copy(&mut s, "Peg", "First", 20);
    suppress(&mut s, &["First"], true);
    peg(&mut s, "Asked", "Peg (2)", 10, 60);
    assert_eq!(bodies(&s).into_keys().collect::<Vec<_>>(), ["Peg", "Peg (2)"]);

    let mut s = Session::default();
    peg(&mut s, "Peg", "Peg", 10, 0);
    copy(&mut s, "Peg", "First", 20);
    steel(&mut s, "Peg (2)");
    let params = json!({"bodies": ["Peg"], "translate": [0, 30, 0], "copy": true});
    run(&mut s, "timeline.redefine", json!({"feature": "First", "command": "solid.move", "params": params}));
    assert_eq!(bodies(&s)["Peg (2)"], ([5.0, 35.0, 5.0], "Steel".to_string()));
}

/// With a feature suppressed, a command that changes no body searches no state for the bodies a feature
/// made, and one that does searches each new state once, as without a suppressed feature.
#[test]
fn a_suppressed_feature_makes_no_command_search_the_bodies_again() {
    let mut counts = Vec::new();
    for suppressed in [false, true] {
        let mut s = Session::default();
        for k in 0..12 {
            peg(&mut s, &format!("Peg {k}"), &format!("Peg {k}"), 10, 20 * k);
        }
        suppress(&mut s, &["Peg 11"], suppressed);
        let reads = |s: &mut Session, command: &str, params: Value| {
            made_bodies_read::take();
            run(s, command, params);
            made_bodies_read::take()
        };
        let idle = reads(&mut s, "parameters.add", json!({"name": "p", "expression": "10 mm"}));
        assert_eq!(idle, 0, "suppressed: {suppressed}");
        let new_body = reads(&mut s, "solid.move", json!({"bodies": ["Peg 0"], "translate": [0, 20, 0], "copy": true, "name": "Copy"}));
        let edited = reads(&mut s, "timeline.edit", json!({"feature": "Peg 5", "set": {"length": 12}}));
        assert_eq!(reads(&mut s, "parameters.change", json!({"name": "p", "expression": "11 mm"})), 0, "suppressed: {suppressed}");
        counts.push((new_body, edited));
    }
    assert!(counts[1].0 <= counts[0].0 && counts[1].1 <= counts[0].1, "a new body, an edit: {counts:?}");
}

/// A bar and `First`, a block joined to it that it touches along an edge only: a body of its own, `Bar (1)`,
/// which is made Steel and lifted 50 mm.
fn bar_and_block(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "o", "expression": "5 mm"}));
    peg(s, "Bar", "Bar", 20, 0);
    block(s, "First", 20, json!(10));
    steel(s, "Bar (1)");
    run(s, "solid.move", json!({"bodies": ["Bar (1)"], "translate": [0, 0, 50], "name": "Lift"}));
}

/// A block 8 mm long at `x` and `y`, joined to the bar. At `y` 10 it touches the bar along an edge.
fn block(s: &mut Session, name: &str, x: i32, y: Value) {
    let block = json!({"length": 8, "width": 10, "height": 10, "corner": [x, y, 0], "operation": "join", "targets": ["Bar"], "name": name});
    run(s, "solid.box", block);
}

/// A join leaves a piece while an earlier join is suppressed or rolled back: as it is made, or later, as a
/// parameter or an edit moves its block to where it touches the bar along an edge only. The earlier join comes
/// back with its piece, which alone is Steel and lifted.
#[test]
fn a_join_made_while_an_earlier_one_is_out_leaves_it_the_name_of_its_piece() {
    for (how, y) in [("made", json!(10)), ("by a parameter", json!("o")), ("by an edit", json!(5))] {
        for rolled in [false, true] {
            let what = format!("{how}, rolled back: {rolled}");
            let mut s = Session::default();
            bar_and_block(&mut s);
            if how != "made" {
                block(&mut s, "New", -8, y.clone());
                // Rolled back, the new join has to stand before the first one.
                if rolled {
                    run(&mut s, "timeline.reorder", json!({"feature": "New", "position": 1}));
                }
            }
            if rolled {
                run(&mut s, "timeline.roll_to", json!({"position": if how == "made" { 1 } else { 2 }}));
            } else {
                suppress(&mut s, &["First", "Lift"], true);
            }
            match how {
                "made" => block(&mut s, "New", -8, y.clone()),
                "by a parameter" => _ = run(&mut s, "parameters.change", json!({"name": "o", "expression": "10 mm"})),
                _ => _ = run(&mut s, "timeline.edit", json!({"feature": "New", "set": {"corner": [-8, 10, 0]}})),
            }
            let new = ("Bar (2)".to_string(), ([-4.0, 15.0, 5.0], "Default".to_string()));
            assert!(bodies(&s).into_iter().any(|body| body == new), "{what}: {:?}", bodies(&s));
            made_bodies_read::take();
            run(&mut s, "parameters.add", json!({"name": "p", "expression": "1 mm"}));
            assert_eq!(made_bodies_read::take(), 0, "{what}: a command that changes no body");
            if rolled {
                run(&mut s, "timeline.roll_to_end", json!({}));
            } else {
                suppress(&mut s, &["First", "Lift"], false);
            }
            builds(&s, &what);
            let first = ("Bar (1)".to_string(), ([24.0, 15.0, 55.0], "Steel".to_string()));
            let bar = ("Bar".to_string(), ([10.0, 5.0, 5.0], "Default".to_string()));
            assert_eq!(bodies(&s), Bodies::from([bar, first, new]), "{what}");
        }
    }
}
