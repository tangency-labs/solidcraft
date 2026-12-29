//! #41327: Move with Copy takes features as well as bodies. Each copy has the material of the body it was
//! copied from either way. The timeline alone does not tell which bodies a feature changed, so the
//! copies of picked features had each other's materials.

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

/// #41598: a Pattern or a Mirror of a picked feature: its copies have the material and the colour of
/// the body the feature made, as those of the body picked have.
#[test]
fn pattern_and_mirror_of_a_feature_keep_the_look_of_its_body() {
    let cases = [
        ("rectangular pattern", "solid.pattern.rectangular", json!({"dir1": [0, 1, 0], "count1": 3, "spacing1": 20})),
        ("circular pattern", "solid.pattern.circular", json!({"axis": {"origin": [50, 50, 0], "dir": [0, 0, 1]}, "count": 3})),
        ("mirror", "solid.mirror", json!({"plane": "YZ"})),
    ];
    for (what, command, more) in cases {
        let made = |pick: Value| {
            let mut s = Session::default();
            solid_box(&mut s, "Block feature", [10, 10, 10], [0, 0, 0], json!({"body_name": "Block"}));
            run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
            run(&mut s, "appearance.assign", json!({"bodies": ["Block"], "color": "#2f353d"}));
            let mut params = more.clone();
            params.as_object_mut().unwrap().extend(pick.as_object().unwrap().clone());
            run(&mut s, command, params);
            let measured = run(&mut s, "inspect.measure", json!({}))["bodies"].clone();
            let mut found: Vec<(String, String, f64, String)> = measured
                .as_array()
                .unwrap()
                .iter()
                .map(|b| {
                    let name = b["name"].as_str().unwrap().to_string();
                    let look = format!("{:?}", s.doc.appearances.bodies.get(&name));
                    (name, b["material"].as_str().unwrap().to_string(), (b["mass_g"].as_f64().unwrap() * 1e4).round() / 1e4, look)
                })
                .collect();
            found.sort_by(|a, b| a.partial_cmp(b).unwrap());
            found
        };
        let (by_feature, by_body) = (made(json!({"features": ["Block feature"]})), made(json!({"bodies": ["Block"]})));
        assert!(by_feature.len() >= 2, "{what}: {by_feature:?}");
        assert!(by_feature.iter().all(|(_, material, _, look)| material == "Steel" && look.contains("[47, 53, 61]")), "{what}: {by_feature:?}");
        // The names of the copies can differ between the two picks: their material, mass and look do not.
        let unnamed = |found: &[(String, String, f64, String)]| {
            found.iter().map(|(_, material, mass, look)| (material.clone(), *mass, look.clone())).collect::<Vec<_>>()
        };
        assert_eq!(unnamed(&by_feature), unnamed(&by_body), "{what}: as the body picked");
    }
}
