//! #41327: Move with Copy takes features as well as bodies. Each copy has the material of the body it was
//! copied from either way. The timeline alone does not tell which bodies a feature changed, so the
//! copies of picked features had each other's materials.
//! #41598: so do Pattern, Mirror and Paste, whose bodies made from a feature had no material at all.

use super::*;

/// Each body with its volume (mm³), material and mass (g).
fn weighed(s: &mut Session) -> Vec<(String, f64, String, f64)> {
    let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
    let round = |v: &Value| (v.as_f64().unwrap() * 1e4).round() / 1e4;
    let of = |b: &Value| {
        let text = |key: &str| b[key].as_str().unwrap().to_string();
        (text("name"), round(&b["volume_mm3"]), text("material"), round(&b["mass_g"]))
    };
    bodies.as_array().unwrap().iter().map(of).collect()
}

/// Steel are exactly the bodies of 125 mm³: `Extra` and its copies.
fn only_extra_is_steel(s: &mut Session, bodies: usize, what: &str) {
    let found = weighed(s);
    assert_eq!(found.len(), bodies, "{what}: {found:?}");
    assert!(found.iter().all(|(_, volume, material, _)| (material == "Steel") == (*volume == 125.0)), "{what}: {found:?}");
}

fn solid_box(s: &mut Session, name: &str, size: [i32; 3], corner: [i32; 3], more: Value) {
    let mut params = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "name": name});
    params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    run(s, "solid.box", params);
}

fn bar(s: &mut Session) {
    solid_box(s, "Bar", [20, 10, 10], [0, 0, 0], json!({"body_name": "Body1"}));
}

/// `Extra`, 125 mm³, in Steel.
fn other(s: &mut Session) {
    solid_box(s, "Other", [5, 5, 5], [60, 0, 0], json!({"body_name": "Extra"}));
    run(s, "material.assign", json!({"bodies": ["Extra"], "material": "Steel"}));
}

fn notch(s: &mut Session) {
    solid_box(s, "Notch", [2, 2, 2], [0, 0, 8], json!({"operation": "cut", "targets": ["Body1"]}));
}

fn copy(s: &mut Session, name: &str, picks: Value, y: i32) {
    let mut params = json!({"bodies": [], "copy": true, "translate": [0, y, 0], "name": name});
    params.as_object_mut().unwrap().extend(picks.as_object().unwrap().clone());
    run(s, "solid.move", params);
}

/// The bar with a notch and `Extra`, copied by their features.
fn copied(s: &mut Session) {
    bar(s);
    other(s);
    notch(s);
    copy(s, "Copy", json!({"body_features": ["Notch", "Other"]}), 100);
}

/// The cases of the issue, and one that picks a body and a feature: the copies weigh what those of the
/// bodies picked one by one do.
#[test]
fn copies_of_picked_features_have_the_materials_of_their_bodies() {
    type Make = fn(&mut Session);
    let second = "Body1 (1)";
    let join = json!({"operation": "join", "targets": ["Body1"]});
    let wide: Make = |s| {
        bar(s);
        other(s);
        // Without targets, the timeline does not say which bodies it cuts.
        solid_box(s, "Wide", [100, 2, 2], [-5, 2, 2], json!({"operation": "cut"}));
    };
    let cut: Make = |s| {
        bar(s);
        solid_box(s, "Second", [1, 30, 30], [6, -10, -10], json!({"operation": "cut", "targets": ["Body1"]}));
        run(s, "material.assign", json!({"bodies": ["Body1 (1)"], "material": "Steel"}));
    };
    let notched: Make = |s| {
        bar(s);
        other(s);
        notch(s);
    };
    let joined = |s: &mut Session| {
        bar(s);
        // It touches the bar along one edge: a body of its own.
        solid_box(s, "Second", [8, 10, 10], [20, 10, 0], join.clone());
        other(s);
    };
    let cases: [(&str, &dyn Fn(&mut Session), Value, Value); 5] = [
        ("notch", &notched, json!({"body_features": ["Notch", "Other"]}), json!(["Body1", "Extra"])),
        ("join", &joined, json!({"body_features": ["Bar", "Other"]}), json!(["Body1", second, "Extra"])),
        ("cut in two", &cut, json!({"body_features": ["Second"]}), json!(["Body1", second])),
        ("cut through two", &wide, json!({"body_features": ["Wide"]}), json!(["Body1", "Extra"])),
        ("a body and a feature", &notched, json!({"bodies": ["Extra"], "body_features": ["Notch"]}), json!(["Extra", "Body1"])),
    ];
    for (what, make, features, bodies) in cases {
        let weigh = |picks: Value| {
            let mut s = Session::default();
            make(&mut s);
            let sources = weighed(&mut s);
            copy(&mut s, "Copy", picks, 100);
            (sources, weighed(&mut s))
        };
        let ((sources, by_feature), (_, by_body)) = (weigh(features), weigh(json!({"bodies": bodies})));
        assert_eq!(by_feature, by_body, "{what}");
        let of = |bodies: &[(String, f64, String, f64)]| {
            let mut all: Vec<(String, String)> = bodies.iter().map(|(_, v, m, g)| (format!("{v} mm3"), format!("{m}, {g} g"))).collect();
            all.sort();
            all
        };
        assert_eq!(of(&by_feature[sources.len()..]), of(&sources), "{what}: the copies weigh what their sources do");
    }
}

/// Copies of copies, and later changes: another material, a rename, Undo and Redo, a source or a picked
/// feature that comes and goes, the history rolled back.
#[test]
fn copies_of_picked_features_follow_their_bodies() {
    let mut s = Session::default();
    copied(&mut s);
    copy(&mut s, "Again", json!({"body_features": ["Copy"]}), 200);
    only_extra_is_steel(&mut s, 6, "copied twice");
    let before = weighed(&mut s);

    run(&mut s, "body.rename", json!({"body": "Extra", "name": "Rod"}));
    only_extra_is_steel(&mut s, 6, "renamed");
    run(&mut s, "edit.undo", json!({}));
    only_extra_is_steel(&mut s, 6, "rename undone");
    for command in ["edit.undo", "edit.redo"] {
        run(&mut s, command, json!({}));
        only_extra_is_steel(&mut s, if command == "edit.undo" { 4 } else { 6 }, command);
    }
    assert_eq!(weighed(&mut s), before);

    for (material, steel) in [("Brass", 0), ("Steel", 3)] {
        run(&mut s, "material.assign", json!({"bodies": ["Extra"], "material": material}));
        let of = |name: &str, found: &[(String, f64, String, f64)]| found.iter().filter(|b| b.2 == name).map(|b| b.1).collect::<Vec<_>>();
        let found = weighed(&mut s);
        assert_eq!((of(material, &found), of("Steel", &found).len()), (vec![125.0; 3], steel), "{found:?}");
    }

    // Without the bar there is one copy, under the name the bar's had.
    for (feature, bodies) in [("Bar", 3), ("Notch", 4), ("Other", 3)] {
        run(&mut s, "timeline.suppress", json!({"features": [feature], "suppressed": true}));
        only_extra_is_steel(&mut s, bodies, &format!("{feature} suppressed"));
        run(&mut s, "timeline.suppress", json!({"features": [feature], "suppressed": false}));
        assert_eq!(weighed(&mut s), before, "{feature} back");
    }
    for (position, bodies) in [(json!(3), 2), (json!(4), 4), (json!("end"), 6)] {
        run(&mut s, "timeline.rollback", json!({"position": position}));
        only_extra_is_steel(&mut s, bodies, &format!("rolled to {position}"));
    }
}

/// Saved and opened again, read by a design that links it, and saved by 0.72.1, which weighed the copies
/// with each other's material. Opening is no change.
#[test]
fn an_opened_design_has_the_materials_of_copied_features() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copies.sc");
    let mut s = Session::default();
    copied(&mut s);
    run(&mut s, "file.save_as", json!({"path": path}));
    let old = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/copy-by-feature-0.72.1.sc");
    for path in [path, old] {
        let what = path.display().to_string();
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        opened.settle_recheck(true);
        only_extra_is_steel(&mut opened, 4, &what);
        assert!(!opened.document_differs(), "{what}");
        let mut host = Session::default();
        run(&mut host, "component.insert_design", json!({"path": path, "name": "Part"}));
        only_extra_is_steel(&mut host, 4, &format!("{what}, linked"));
    }
}

/// A design no evaluation has told the sources: where the timeline misses one, no copy has a material
/// rather than another's. Where it has them all, it is still used.
#[test]
fn without_an_evaluation_no_copy_has_the_material_of_another_body() {
    let mut s = Session::default();
    copied(&mut s);
    let copies = |doc: &solidcraft_doc::Document| ["Body1 (2)", "Extra (2)"].map(|name| doc.body_material(name));
    assert_eq!(copies(&s.doc), ["Default", "Steel"]);
    let unevaluated = |s: &Session| solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(copies(&unevaluated(&s)), ["Default", "Default"]);

    let mut s = Session::default();
    bar(&mut s);
    other(&mut s);
    copy(&mut s, "Copy", json!({"body_features": ["Bar", "Other"]}), 100);
    assert_eq!(copies(&unevaluated(&s)), ["Default", "Steel"]);
}

/// A pattern or mirror of the picked features, and what it is called in a failed check.
fn copiers(features: &[&str]) -> [(&'static str, Value); 4] {
    [
        ("solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": 3, "spacing1": 50, "name": "Copies"})),
        ("solid.pattern.circular", json!({"features": features, "axis": "X", "count": 2, "angle": 180, "name": "Copies"})),
        ("solid.mirror", json!({"features": features, "plane": {"origin": [0, 40, 0], "normal": [0, 1, 0]}, "name": "Copies"})),
        (
            "solid.pattern.rectangular",
            json!({"features": features, "dir1": [0, 1, 0], "count1": 3, "spacing1": 50, "name": "Copies", "body_name_template": "Copy {i}.{j}"}),
        ),
    ]
}

/// #41598: a body made from the feature of a Steel body is Steel, as one made from the body is, whether by a
/// pattern, a mirror or Paste. It takes the body's colour and what `body.mass` says of it too.
#[test]
fn bodies_made_from_a_feature_are_what_its_body_is() {
    let mut all = copiers(&["Block feature"]).to_vec();
    all.push(("timeline.paste", json!({"translate": [40, 0, 0]})));
    for left_out in [false, true] {
        for (command, params) in &all {
            let mut s = Session::default();
            solid_box(&mut s, "Block feature", [10, 10, 10], [0, 5, 0], json!({"body_name": "Block"}));
            run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
            run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#d01c1c"}));
            run(&mut s, "body.mass", json!({"body": "Block", "include": !left_out}));
            run(&mut s, "timeline.copy", json!({"features": ["Block feature"]}));
            run(&mut s, command, params.clone());
            let found = weighed(&mut s);
            assert!(found.len() > 1, "{command}: {found:?}");
            for (name, volume, material, mass) in &found {
                assert_eq!((*volume, material.as_str()), (1000.0, "Steel"), "{command} {name}: {found:?}");
                assert_eq!(*mass, if left_out { 0.0 } else { 7.85 }, "{command} {name}: {found:?}");
                assert_eq!(s.doc.appearances.bodies.get(name), s.doc.appearances.bodies.get("Block"), "{command} {name}");
            }
        }
    }
}

/// Features of two bodies in one pattern or mirror: each new body has the material of its own source, not of
/// the other one, and follows it later. A cut among the features makes no body and shifts none.
#[test]
fn bodies_made_from_features_of_two_bodies_keep_them_apart() {
    for features in [["Bar", "Notch", "Other"], ["Other", "Bar", "Notch"]] {
        for (command, params) in copiers(&features) {
            let what = format!("{command} {params}");
            let mut s = Session::default();
            bar(&mut s);
            other(&mut s);
            notch(&mut s);
            run(&mut s, command, params.clone());
            let before = weighed(&mut s);
            only_extra_is_steel(&mut s, before.len(), &what);
            let steel = before.iter().filter(|b| b.2 == "Steel").count();
            assert_eq!(steel * 2, before.len(), "{what}: {before:?}");

            run(&mut s, "body.rename", json!({"body": "Extra", "name": "Rod"}));
            only_extra_is_steel(&mut s, before.len(), &format!("{what}, renamed"));
            run(&mut s, "edit.undo", json!({}));
            run(&mut s, "material.assign", json!({"bodies": ["Extra"], "material": "Brass"}));
            assert_eq!(weighed(&mut s).iter().filter(|b| b.2 == "Brass").count(), steel, "{what}: another material");
            run(&mut s, "edit.undo", json!({}));
            run(&mut s, "timeline.suppress", json!({"features": ["Bar", "Notch"], "suppressed": true}));
            run(&mut s, "timeline.suppress", json!({"features": ["Bar", "Notch"], "suppressed": false}));
            assert_eq!(weighed(&mut s), before, "{what}: a feature that went and came back");

            // A material set on one copy stays its own.
            let copy = before.iter().rev().find(|b| b.2 == "Steel").unwrap().0.clone();
            run(&mut s, "material.assign", json!({"bodies": [copy.clone()], "material": "Copper"}));
            run(&mut s, "material.assign", json!({"bodies": ["Extra"], "material": "Brass"}));
            let found = weighed(&mut s);
            assert_eq!(found.iter().find(|b| b.0 == copy).unwrap().2, "Copper", "{what}: {found:?}");
            assert_eq!(found.iter().filter(|b| b.2 == "Brass").count(), steel - 1, "{what}: {found:?}");
        }
    }
}

/// More copies later, and a pattern of a pattern: the new ones are Steel and red too.
#[test]
fn more_copies_of_a_feature_are_what_its_body_is() {
    let mut s = Session::default();
    other(&mut s);
    run(&mut s, "appearance.assign", json!({"bodies": ["Extra"], "color": "#d01c1c"}));
    let row = json!({"features": ["Other"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "name": "Row"});
    let id = run(&mut s, "solid.pattern.rectangular", row)["feature"].clone();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"pattern": {"count1": "4"}}}));
    only_extra_is_steel(&mut s, 4, "four in a row");
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Row"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": "Rows"}));
    let found = weighed(&mut s);
    assert!(found.len() > 4, "{found:?}");
    only_extra_is_steel(&mut s, found.len(), "a pattern of the row");
    for (name, ..) in &found {
        assert_eq!(s.doc.appearances.bodies.get(name), s.doc.appearances.bodies.get("Extra"), "{name}");
    }
}

/// A pattern or mirror of a pattern or mirror: each new body has the material and colour of the body it
/// repeats, set on that one alone, not of the first body of all. Without a material of its own, that body
/// passes the first one's on.
#[test]
fn copies_of_a_copy_are_what_that_copy_is() {
    let row = json!({"features": ["Seed"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "Row"});
    let mirror = json!({"features": ["Seed"], "plane": {"origin": [0, 20, 0], "normal": [0, 1, 0]}, "name": "Row"});
    let rows = |of: &str| json!({"features": [of], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": format!("{of}s")});
    let over = json!({"features": ["Row"], "plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "name": "Over"});
    let (pattern, reflect) = ("solid.pattern.rectangular", "solid.mirror");
    let cases = [
        ("a pattern of a pattern", vec![(pattern, row.clone()), (pattern, rows("Row"))], 2),
        ("a mirror of a pattern", vec![(pattern, row.clone()), (reflect, over)], 1),
        ("a pattern of a mirror", vec![(reflect, mirror), (pattern, rows("Row"))], 2),
        (
            "a pattern of a pattern of a pattern",
            vec![
                (pattern, row),
                (pattern, rows("Row")),
                (pattern, {
                    let mut higher = rows("Rows");
                    higher["dir1"] = json!([0, 0, 1]);
                    higher
                }),
            ],
            6,
        ),
    ];
    for (what, steps, copper) in cases {
        for reopened in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("rows.sc");
            let mut s = Session::default();
            solid_box(&mut s, "Seed", [10, 10, 10], [0, 0, 0], json!({"body_name": "Block"}));
            run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
            let (first, more) = steps.split_first().unwrap();
            run(&mut s, first.0, first.1.clone());
            let second = weighed(&mut s)[1].0.clone();
            run(&mut s, "material.assign", json!({"bodies": [second.clone()], "material": "Copper"}));
            run(&mut s, "appearance.assign", json!({"bodies": [second.clone()], "color": "#d01c1c"}));
            if reopened {
                run(&mut s, "file.save_as", json!({"path": path}));
                s = Session::default();
                run(&mut s, "doc.open", json!({"path": path}));
            }
            for (command, params) in more {
                run(&mut s, command, params.clone());
            }
            let count = |s: &mut Session, material: &str| weighed(s).iter().filter(|b| b.2 == material).count();
            let found = weighed(&mut s);
            // Copper are the second body and its copies, which stand beside it.
            assert_eq!(count(&mut s, "Copper"), copper + 1, "{what}, reopened {reopened}: {found:?}");
            assert_eq!(count(&mut s, "Steel"), found.len() - copper - 1, "{what}, reopened {reopened}: {found:?}");
            for (name, _, material, _) in &found {
                let red = s.doc.appearances.bodies.get(name) == s.doc.appearances.bodies.get(&second);
                assert_eq!(red, material == "Copper", "{what}, reopened {reopened}, {name}");
            }
            let state = s.model.state();
            let center = |name: &str| state.body(name).unwrap().body.exact_bounds().unwrap().center();
            for (name, _, material, _) in &found {
                let beside = (center(name).y - center(&second).y).abs() < 1e-6;
                assert_eq!(beside, material == "Copper", "{what}, reopened {reopened}, {name}: {found:?}");
            }

            run(&mut s, "body.rename", json!({"body": "Block", "name": "Rod"}));
            run(&mut s, "body.rename", json!({"body": second, "name": "Second"}));
            assert_eq!(count(&mut s, "Copper"), copper + 1, "{what}, reopened {reopened}, renamed");
            run(&mut s, "material.assign", json!({"bodies": ["Second"], "material": "Brass"}));
            run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"length": "9"}}));
            assert_eq!(count(&mut s, "Brass"), copper + 1, "{what}, reopened {reopened}, another material");
        }
    }
}

/// The copies of a grid keep their numbers when a count changes (#39109), so they are no longer counted in
/// order: what repeats the grid still takes the material of the copy it repeats, made before the change or
/// after it.
#[test]
fn copies_of_a_grid_whose_count_changed_are_what_the_grids_copies_are() {
    let grid = json!({
        "features": ["Other"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "dir2": [1, 0, 0], "count2": 2, "spacing2": 20, "name": "Grid"
    });
    let above = json!({"features": ["Grid"], "dir1": [0, 0, 1], "count1": 2, "spacing1": 20, "name": "Above"});
    for before in [true, false] {
        for (painted, counts) in [(1, ["3", "2"]), (2, ["3", "4"]), (3, ["4", "3"]), (4, ["3", "2"])] {
            let what = format!("copy {painted}, then {counts:?}, repeated before {before}");
            let mut s = Session::default();
            other(&mut s);
            let id = run(&mut s, "solid.pattern.rectangular", grid.clone())["feature"].clone();
            let copper = weighed(&mut s)[painted].0.clone();
            run(&mut s, "material.assign", json!({"bodies": [copper], "material": "Copper"}));
            if before {
                run(&mut s, "solid.pattern.rectangular", above.clone());
            }
            for count in counts {
                run(&mut s, "timeline.edit", json!({"feature": id, "set": {"pattern": {"count2": count}}}));
            }
            if !before {
                run(&mut s, "solid.pattern.rectangular", above.clone());
            }
            let found = weighed(&mut s);
            let state = s.model.state();
            // Where each body stands in its layer, and which layer that is.
            let mut layers = [Vec::new(), Vec::new()];
            for (name, _, material, _) in &found {
                let at = state.body(name).unwrap().body.exact_bounds().unwrap().center();
                layers[usize::from(at.z > 10.0)].push(((at.x.round() as i64, at.y.round() as i64), material.clone()));
            }
            // The seed itself is not repeated, only the grid's copies are.
            let seed = (63, 3);
            let [mut below, mut above] = layers;
            below.retain(|(at, _)| *at != seed);
            above.retain(|(at, _)| *at != seed);
            below.sort();
            above.sort();
            assert_eq!(below.iter().filter(|b| b.1 == "Copper").count(), 1, "{what}: {found:?}");
            assert_eq!(above, below, "{what}: {found:?}");
        }
    }
}

/// What a pattern or mirror made from a feature takes the body's new colour while it is switched off, as what
/// it makes from a body does (#43214), and the new material. With the features of two bodies, one of them off
/// too, no copy takes the other body's colour.
#[test]
fn copies_of_a_feature_that_are_switched_off_come_back_as_its_body_is() {
    for (command, params) in copiers(&["Other"]) {
        let mut s = Session::default();
        other(&mut s);
        run(&mut s, command, params);
        let made = weighed(&mut s).len();
        run(&mut s, "timeline.suppress", json!({"feature": "Copies", "suppressed": true}));
        run(&mut s, "appearance.assign", json!({"bodies": ["Extra"], "color": "#d01c1c"}));
        run(&mut s, "material.assign", json!({"bodies": ["Extra"], "material": "Brass"}));
        run(&mut s, "timeline.suppress", json!({"feature": "Copies", "suppressed": false}));
        let found = weighed(&mut s);
        assert_eq!(found.len(), made, "{command}");
        for (name, _, material, _) in &found {
            assert_eq!(material, "Brass", "{command} {name}: {found:?}");
            assert!(s.doc.appearances.bodies.contains_key(name), "{command} {name}");
        }
    }
    for (command, params) in copiers(&["Bar", "Other"]) {
        let mut s = Session::default();
        bar(&mut s);
        other(&mut s);
        run(&mut s, command, params);
        run(&mut s, "timeline.suppress", json!({"features": ["Bar", "Copies"], "suppressed": true}));
        run(&mut s, "appearance.assign", json!({"bodies": ["Extra"], "color": "#d01c1c"}));
        run(&mut s, "timeline.suppress", json!({"features": ["Bar", "Copies"], "suppressed": false}));
        let found = weighed(&mut s);
        only_extra_is_steel(&mut s, found.len(), command);
        for (name, volume, ..) in &found {
            assert!(*volume == 125.0 || !s.doc.appearances.bodies.contains_key(name), "{command} {name}");
        }
    }
}

/// A copy that was given the default material and no colour, beside a Steel and red first body, is pasted so.
#[test]
fn a_pasted_copy_keeps_the_default_material_of_its_original() {
    // Not the pattern with a name template: its names are taken, so it makes no bodies once pasted.
    for (command, params) in copiers(&["Seed"]).into_iter().filter(|(_, params)| params.get("body_name_template").is_none()) {
        let mut s = Session::default();
        solid_box(&mut s, "Seed", [10, 10, 10], [0, 0, 0], json!({"body_name": "Block"}));
        run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
        run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#d01c1c"}));
        run(&mut s, command, params.clone());
        let copies: Vec<String> = weighed(&mut s).into_iter().map(|b| b.0).filter(|name| name != "Block").collect();
        run(&mut s, "material.assign", json!({"bodies": copies, "material": "Default"}));
        run(&mut s, "appearance.assign", json!({"bodies": copies, "color": null}));
        assert!(copies.iter().all(|name| !s.doc.appearances.bodies.contains_key(name)), "{command}");
        run(&mut s, "timeline.copy", json!({"features": ["Copies"]}));
        run(&mut s, "timeline.paste", json!({"translate": [40, 0, 0]}));
        let found = weighed(&mut s);
        assert_eq!(found.len(), 1 + 2 * copies.len(), "{command}: {found:?}");
        for (name, _, material, _) in &found {
            assert_eq!(material == "Steel", name == "Block", "{command} {name}: {found:?}");
            assert_eq!(s.doc.appearances.bodies.contains_key(name), name == "Block", "{command} {name}");
        }
    }
}

/// Saved and opened again, and read by a design that links it.
#[test]
fn an_opened_design_has_the_materials_of_bodies_made_from_features() {
    let dir = tempfile::tempdir().unwrap();
    for (k, (command, params)) in copiers(&["Bar", "Notch", "Other"]).into_iter().enumerate() {
        let path = dir.path().join(format!("copies{k}.sc"));
        let mut s = Session::default();
        bar(&mut s);
        other(&mut s);
        notch(&mut s);
        run(&mut s, command, params);
        let made = weighed(&mut s);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert_eq!(weighed(&mut opened), made, "{command}: as opened");
        opened.settle_recheck(true);
        assert_eq!(weighed(&mut opened), made, "{command}: checked");
        assert!(!opened.document_differs(), "{command}");
        let mut host = Session::default();
        run(&mut host, "component.insert_design", json!({"path": path, "name": "Part"}));
        only_extra_is_steel(&mut host, made.len(), &format!("{command}, linked"));
    }
}

/// A pattern that joins its copies: the pieces that stay apart are Steel, also once they have joined and come
/// apart again while the pattern was suppressed in a file.
#[test]
fn joined_copies_of_a_feature_are_what_its_body_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("joined.sc");
    let mut s = Session::default();
    solid_box(&mut s, "Seed", [10, 10, 10], [0, 0, 0], json!({"body_name": "Block"}));
    run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
    let row = json!({"features": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 15, "join": true, "name": "Row"});
    run(&mut s, "solid.pattern.rectangular", row);
    let apart = weighed(&mut s);
    assert_eq!(apart.len(), 3, "{apart:?}");
    assert!(apart.iter().all(|b| b.2 == "Steel"), "{apart:?}");

    run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"length": "16"}}));
    let joined = weighed(&mut s);
    assert!(joined.len() == 1 && joined[0].2 == "Steel", "{joined:?}");
    run(&mut s, "timeline.suppress", json!({"feature": "Row", "suppressed": true}));
    run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"length": "10"}}));
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    run(&mut opened, "timeline.suppress", json!({"feature": "Row", "suppressed": false}));
    assert_eq!(weighed(&mut opened), apart, "apart again");
}

/// #45079: the fixture, saved by 0.76.0, holds boxes with a colour and the copies patterns made of
/// their features, which have none but for `Block (3)`: a pattern, a pattern of that pattern
/// (`Again`), a colour and an identification colour set after their pattern (`Later`), one pattern of
/// two features (`Pair`), a suppressed pattern (`Quiet`) and a component (`Inner`).
const WITHOUT_COLOUR: &str = "src/tests/fixtures/copies-without-colour-0.76.0.sc";

/// Each copy in that design and the body whose colour it takes. `Block (3)` has its own, which the
/// copy of it takes too.
const COPIES_AND_SOURCES: [(&str, &str); 9] = [
    ("Block (2)", "Block"),
    ("Block (4)", "Block"),
    ("Block (5)", "Block (3)"),
    ("Later (2)", "Later"),
    ("Left (2)", "Left"),
    ("Right (2)", "Right"),
    ("Quiet (2)", "Quiet"),
    ("Inner (2)", "Inner"),
    ("Block (3)", "Block (3)"),
];

fn open(path: &std::path::Path) -> Session {
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    s
}

fn colour(s: &Session, body: &str) -> Option<[u8; 3]> {
    s.doc.appearances.bodies.get(body).map(|look| look.color)
}

fn each_copy_has_its_sources_colour(s: &Session, what: &str) {
    for (copy, source) in COPIES_AND_SOURCES {
        assert!(colour(s, source).is_some(), "{what}: {source}");
        assert_eq!(colour(s, copy), colour(s, source), "{what}: {copy}");
    }
}

#[test]
fn an_older_designs_copies_take_their_sources_colours_as_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(WITHOUT_COLOUR));
    assert!(!s.document_differs(), "opening is no change");
    assert_eq!(colour(&s, "Block (2)"), Some([0x11, 0x22, 0x33]));
    assert_eq!(colour(&s, "Block (3)"), Some([0, 0xff, 0]), "a copy's own colour stays");
    each_copy_has_its_sources_colour(&s, "opened");
    assert_eq!(s.doc.identification_body("Later (2)").map(|t| t.color), Some([0xaa, 0, 0xaa]));
    assert!(s.doc.identification_body("Block (2)").is_none());

    // Later changes of the source reach them, and a suppressed pattern comes back coloured.
    run(&mut s, "appearance.assign", json!({"bodies": ["Block", "Quiet"], "color": "#abcdef"}));
    run(&mut s, "timeline.suppress", json!({"features": ["QuietRow"], "suppressed": false}));
    for copy in ["Block (2)", "Block (4)", "Quiet (2)"] {
        assert_eq!(colour(&s, copy), Some([0xab, 0xcd, 0xef]), "{copy}");
    }
    assert_eq!(colour(&s, "Block (3)"), Some([0, 0xff, 0]));

    // A colour taken off a copy stays off, also saved and opened again.
    run(&mut s, "appearance.assign", json!({"bodies": ["Later (2)"], "clear": true}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 500, 0]}));
    assert_eq!(colour(&s, "Later (2)"), None);
    let path = dir.path().join("saved.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let s = open(&path);
    assert_eq!(colour(&s, "Later (2)"), None, "saved since: opens as it was saved");
    assert_eq!(colour(&s, "Block (2)"), Some([0xab, 0xcd, 0xef]));
}

/// A design saved by a build whose copies already took their source's material and colour (format 108)
/// opens as it was saved: a copy without a colour has had it taken off.
#[test]
fn a_design_saved_since_copies_took_colours_opens_as_saved() {
    let mut s = Session::default();
    other(&mut s);
    run(&mut s, "appearance.assign", json!({"bodies": ["Extra"], "color": "#d01c1c"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Other"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Extra (2)"], "clear": true}));
    for (format, opened) in [("solidcraft/108", None), ("solidcraft/107", Some([0xd0, 0x1c, 0x1c]))] {
        let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        file["format"] = json!(format);
        file.as_object_mut().unwrap().remove("format_pending");
        let read = Session::opened(solidcraft_doc::Document::from_json(&file.to_string()).unwrap(), None).located(None);
        assert_eq!(colour(&read, "Extra (2)"), opened, "{format}");
    }
}

/// An active configuration that sets a copy's appearance says what it is: the source's colour is not
/// put over it.
#[test]
fn a_configuration_that_sets_a_copys_appearance_keeps_it() {
    let mut s = Session::default();
    other(&mut s);
    run(&mut s, "appearance.assign", json!({"bodies": ["Extra"], "color": "#d01c1c"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Other"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Extra (2)"], "clear": true}));
    run(&mut s, "config.column", json!({"appearance": "Extra (2)"}));
    run(&mut s, "config.row", json!({"name": "Bare"}));
    run(&mut s, "config.activate", json!({"row": "Bare"}));
    let mut doc = (*s.doc).clone();
    doc.give_older_copies_looks();
    assert_eq!(doc.appearances.bodies.get("Extra (2)"), None);
}
