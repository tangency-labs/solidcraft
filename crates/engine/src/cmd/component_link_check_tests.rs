//! `component.links_check` and the `realign` and `dry_run` of `component.update_links` (#24249).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn folder(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-links-check-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A body of a design: its name, edge length, x position and material.
type Part = (&'static str, u32, u32, &'static str);

/// A saved design of boxes, in this build order, each a body of its own.
fn boxes(path: &Path, parts: &[Part]) {
    let mut s = Session::default();
    for (name, size, x, material) in parts {
        run(&mut s, "solid.box", json!({"length": size, "width": size, "height": size, "body_name": name, "corner": [x, 0, 0], "operation": "new"}));
        run(&mut s, "material.assign", json!({"bodies": [name], "material": material}));
    }
    run(&mut s, "file.save", json!({"path": path}));
}

/// Like `boxes` of `Plate` (10) and `Lid` (20), with `Plate` named `plate` and made of the
/// material `material` this design defines, of this density.
fn defined(path: &Path, plate: &str, material: &str, density: f64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": plate, "corner": [0, 0, 0]}));
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: material.into(),
        density,
        origin: None,
        appearance: None,
        physical_card: None,
    });
    run(&mut s, "material.assign", json!({"bodies": [plate], "material": material}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Lid", "corner": [50, 0, 0]}));
    run(&mut s, "material.assign", json!({"bodies": ["Lid"], "material": "Aluminum"}));
    run(&mut s, "file.save", json!({"path": path}));
}

/// Two bodies on top of each other, equal in everything but their names.
fn twins(path: &Path, first: &str, second: &str) {
    let mut s = Session::default();
    for name in [first, second] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": name, "operation": "new"}));
    }
    run(&mut s, "file.save", json!({"path": path}));
}

const V1: [Part; 2] = [("Plate", 10, 0, "Steel"), ("Lid", 20, 50, "Aluminum")];

/// The design `v1` saved in a folder of its own, and a session that links it as `Sub`: the
/// folder, the file, the session and the component.
fn linked(case: &str, v1: &[Part]) -> (PathBuf, PathBuf, Session, u64) {
    let dir = folder(case);
    let file = dir.join("child.sc");
    boxes(&file, v1);
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}))["component"].as_u64().unwrap();
    (dir, file, s, component)
}

/// The design saved over by another version of itself, as `build` writes it.
fn change(dir: &Path, file: &Path, build: impl FnOnce(&Path)) {
    let next = dir.join("next.sc");
    build(&next);
    std::fs::copy(&next, file).unwrap();
}

/// Each body of `component` by name: its volume rounded to mm³ and its material.
fn bodies_of(s: &Session, component: u64) -> BTreeMap<String, (i64, String)> {
    s.model
        .state()
        .bodies
        .iter()
        .filter(|b| b.component == component)
        .map(|b| (b.name.clone(), (b.volume().unwrap_or_default().round() as i64, s.doc.body_material(&b.name))))
        .collect()
}

fn names_of(s: &Session, component: u64) -> Vec<String> {
    bodies_of(s, component).into_keys().collect()
}

fn kinds(reply: &Value) -> Vec<String> {
    reply["realigned"].as_array().map(|all| all.iter().filter_map(|c| c["kind"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn change_of<'a>(reply: &'a Value, kind: &str) -> &'a Value {
    reply["realigned"].as_array().and_then(|all| all.iter().find(|c| c["kind"] == kind)).unwrap_or_else(|| panic!("no `{kind}` change in {reply}"))
}

#[test]
fn a_link_that_is_what_the_file_gives_checks_clean() {
    let (dir, _, mut s, component) = linked("clean", &V1);
    let checked = run(&mut s, "component.links_check", json!({}));
    let link = &checked["links"][0];
    assert_eq!(checked["links"].as_array().map(Vec::len), Some(1), "{checked}");
    assert_eq!(link["component"], component, "{checked}");
    assert_eq!(link["status"], "clean", "{checked}");
    assert_eq!(link["changed"], false, "{checked}");
    assert_eq!(link["diverged"], json!([]), "{checked}");
    assert_eq!(link["bodies"], json!([]), "{checked}");
    assert_eq!(link["missing_materials"], json!([]), "{checked}");
    // Asking for one component is the same answer; a component that is not linked is refused.
    assert_eq!(run(&mut s, "component.links_check", json!({"component": "Sub"}))["links"][0]["status"], "clean");
    assert!(s.execute("component.links_check", &json!({"component": "Nope"})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_body_the_child_renamed_is_found_by_its_geometry() {
    let (dir, file, mut s, _) = linked("renamed", &V1);
    change(&dir, &file, |p| boxes(p, &[("Base", 10, 0, "Steel"), ("Lid", 20, 50, "Aluminum")]));
    let checked = run(&mut s, "component.links_check", json!({}));
    let link = &checked["links"][0];
    assert_eq!(link["status"], "stale", "{checked}");
    assert_eq!(link["changed"], true, "{checked}");
    assert_eq!(link["diverged"], json!(["names"]), "{checked}");
    let drift = link["bodies"].as_array().unwrap();
    assert_eq!(drift.len(), 1, "{checked}");
    assert_eq!(drift[0]["body"], "Plate", "{checked}");
    assert_eq!(drift[0]["child"], "Base", "{checked}");
    assert_eq!(drift[0]["matched_by"], "geometry", "{checked}");
    assert_eq!(drift[0]["differs"], json!(["name"]), "{checked}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_change_of_material_alone_makes_the_link_stale() {
    let (dir, file, mut s, _) = linked("material-only", &V1);
    change(&dir, &file, |p| boxes(p, &[("Plate", 10, 0, "Brass"), ("Lid", 20, 50, "Aluminum")]));
    let checked = run(&mut s, "component.links_check", json!({}));
    let link = &checked["links"][0];
    assert_eq!(link["status"], "stale", "{checked}");
    assert_eq!(link["changed"], true, "{checked}");
    assert_eq!(link["diverged"], json!(["materials"]), "{checked}");
    assert_eq!(link["bodies"].as_array().map(Vec::len), Some(1), "{checked}");
    let drift = &link["bodies"][0];
    assert_eq!(drift["body"], "Plate", "{checked}");
    assert_eq!(drift["matched_by"], "name", "{checked}");
    assert_eq!(drift["differs"], json!(["material"]), "{checked}");
    assert_eq!(drift["material"], "Steel", "{checked}");
    assert_eq!(drift["child_material"], "Brass", "{checked}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_change_of_geometry_is_reported_with_both_measures() {
    let (dir, file, mut s, _) = linked("geometry", &V1);
    change(&dir, &file, |p| boxes(p, &[("Plate", 12, 0, "Steel"), ("Lid", 20, 50, "Aluminum")]));
    let checked = run(&mut s, "component.links_check", json!({}));
    let link = &checked["links"][0];
    assert_eq!(link["status"], "stale", "{checked}");
    assert_eq!(link["diverged"], json!(["geometry"]), "{checked}");
    let drift = &link["bodies"][0];
    assert_eq!(drift["body"], "Plate", "{checked}");
    assert_eq!(drift["differs"], json!(["geometry"]), "{checked}");
    assert!((drift["volume_mm3"].as_f64().unwrap() - 1000.0).abs() < 1e-3, "{checked}");
    assert!((drift["child_volume_mm3"].as_f64().unwrap() - 1728.0).abs() < 1e-3, "{checked}");
    assert!((drift["center_mm"][0].as_f64().unwrap() - 5.0).abs() < 1e-3, "{checked}");
    assert!((drift["child_center_mm"][0].as_f64().unwrap() - 6.0).abs() < 1e-3, "{checked}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_material_the_child_defines_and_this_design_lacks_is_reported() {
    let (dir, file, mut s, _) = linked("missing-material", &V1);
    change(&dir, &file, |p| defined(p, "Plate", "Workshop alloy", 4.2));
    let checked = run(&mut s, "component.links_check", json!({}));
    let link = &checked["links"][0];
    assert_eq!(link["status"], "stale", "{checked}");
    assert_eq!(link["diverged"], json!(["materials"]), "{checked}");
    let missing = link["missing_materials"].as_array().unwrap();
    assert_eq!(missing.len(), 1, "{checked}");
    assert_eq!(missing[0]["name"], "Workshop alloy", "{checked}");
    assert!((missing[0]["density_g_cm3"].as_f64().unwrap() - 4.2).abs() < 1e-9, "{checked}");
    assert_eq!(missing[0]["bodies"], json!(["Plate"]), "{checked}");
    // Updating brings the definition in: nothing is missing then, and the link is clean.
    run(&mut s, "component.update_links", json!({}));
    let after = run(&mut s, "component.links_check", json!({}));
    assert_eq!(after["links"][0]["missing_materials"], json!([]), "{after}");
    assert_eq!(after["links"][0]["status"], "clean", "{after}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_that_is_gone_is_not_compared() {
    let (dir, file, mut s, _) = linked("gone", &V1);
    std::fs::remove_file(&file).unwrap();
    let checked = run(&mut s, "component.links_check", json!({}));
    let link = &checked["links"][0];
    assert_eq!(link["status"], "unchecked", "{checked}");
    assert!(link["reason"].is_string(), "{checked}");
    assert_eq!(link["bodies"], json!([]), "{checked}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_names_gives_a_renamed_body_its_new_name_in_one_undo_step() {
    let (dir, file, mut s, component) = linked("realign-names", &V1);
    change(&dir, &file, |p| boxes(p, &[("Base", 10, 0, "Steel"), ("Lid", 20, 50, "Aluminum")]));
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert_eq!(updated["refused"], Value::Null, "nothing is refused: {updated}");
    let rename = change_of(&updated, "name");
    assert_eq!((&rename["from"], &rename["to"]), (&json!("Plate"), &json!("Base")), "{updated}");
    assert_eq!(change_of(&updated, "identity")["matched_by"], "geometry", "{updated}");
    assert!(updated.get("dry_run").is_none(), "{updated}");
    assert_eq!(names_of(&s, component), ["Base", "Lid"]);
    assert_eq!(run(&mut s, "component.links_check", json!({}))["links"][0]["status"], "clean");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names_of(&s, component), ["Lid", "Plate"], "one undo step takes the update and the rename back");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_names_keeps_what_each_body_carries_when_the_child_lists_them_in_another_order() {
    let v1 = [("PartA", 10, 0, "Aluminum"), ("PartB", 20, 50, "Steel"), ("PartC", 30, 100, "Brass")];
    let (dir, file, mut s, component) = linked("realign-reordered", &v1);
    run(&mut s, "body.rename", json!({"body": "PartB", "name": "Bracket"}));
    run(&mut s, "material.assign", json!({"bodies": ["Bracket"], "material": "Copper"}));
    // Every body renamed and the list turned round: only the geometry tells which is which.
    change(&dir, &file, |p| boxes(p, &[("Gamma", 30, 100, "Brass"), ("Alpha", 10, 0, "Aluminum"), ("Beta", 20, 50, "Steel")]));
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    let want = [("Alpha", (1000, "Aluminum")), ("Beta", (8000, "Copper")), ("Gamma", (27000, "Brass"))];
    assert_eq!(bodies_of(&s, component), BTreeMap::from(want.map(|(n, (v, m))| (n.to_string(), (v, m.to_string())))), "{updated}");
    assert_eq!(kinds(&updated).iter().filter(|k| *k == "name").count(), 3, "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_materials_imports_the_definition_and_overrides_a_local_material() {
    let (dir, file, mut s, component) = linked("realign-materials", &V1);
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Brass"}));
    change(&dir, &file, |p| defined(p, "Plate", "Workshop alloy", 4.2));
    // The update alone keeps what this design chose for the body.
    let (dir_plain, file_plain, mut plain, _) = linked("realign-materials-plain", &V1);
    run(&mut plain, "material.assign", json!({"bodies": ["Plate"], "material": "Brass"}));
    change(&dir_plain, &file_plain, |p| defined(p, "Plate", "Workshop alloy", 4.2));
    run(&mut plain, "component.update_links", json!({}));
    assert_eq!(plain.doc.body_material("Plate"), "Brass");
    let _ = std::fs::remove_dir_all(dir_plain);
    let updated = run(&mut s, "component.update_links", json!({"realign": "materials"}));
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    assert_eq!(s.doc.body_material("Plate"), "Workshop alloy", "{updated}");
    assert_eq!(s.doc.user_material("Workshop alloy").map(|m| m.density), Some(4.2), "{updated}");
    assert_eq!(names_of(&s, component), ["Lid", "Plate"], "materials leave the names alone");
    let material = change_of(&updated, "material");
    assert_eq!((&material["from"], &material["to"]), (&json!("Brass"), &json!("Workshop alloy")), "{updated}");
    assert_eq!(change_of(&updated, "material_definition")["to"], "Workshop alloy", "{updated}");
    assert!(!kinds(&updated).iter().any(|k| k == "name"), "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_all_does_both_and_is_one_undo_step() {
    let (dir, file, mut s, component) = linked("realign-all", &V1);
    // A material chosen in this design stays through the update alone.
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Brass"}));
    change(&dir, &file, |p| defined(p, "Base", "Workshop alloy", 4.2));
    let updated = run(&mut s, "component.update_links", json!({"realign": "all"}));
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    assert_eq!(updated["updated"], json!(["Sub"]), "{updated}");
    for kind in ["identity", "name", "material", "material_definition"] {
        change_of(&updated, kind);
    }
    assert_eq!(names_of(&s, component), ["Base", "Lid"]);
    assert_eq!(s.doc.body_material("Base"), "Workshop alloy");
    let checked = run(&mut s, "component.links_check", json!({}));
    assert_eq!(checked["links"][0]["status"], "clean", "{checked}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names_of(&s, component), ["Lid", "Plate"]);
    assert_eq!(s.doc.body_material("Plate"), "Brass");
    assert!(s.doc.user_material("Workshop alloy").is_none(), "the definition went with the step");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn dry_run_reports_what_realign_would_do_and_changes_nothing() {
    let (dir, file, mut s, component) = linked("dry-run", &V1);
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Brass"}));
    change(&dir, &file, |p| defined(p, "Base", "Workshop alloy", 4.2));
    let before = s.doc.clone();
    let dry = run(&mut s, "component.update_links", json!({"realign": "all", "dry_run": true}));
    assert_eq!(dry["dry_run"], true, "{dry}");
    assert_eq!(dry["updated"], json!(["Sub"]), "{dry}");
    for kind in ["identity", "name", "material", "material_definition"] {
        change_of(&dry, kind);
    }
    assert!(*s.doc == *before, "the design is as it was");
    assert_eq!(names_of(&s, component), ["Lid", "Plate"]);
    assert_eq!(s.doc.body_material("Plate"), "Brass");
    assert!(s.doc.user_material("Workshop alloy").is_none());
    assert_eq!(run(&mut s, "component.links_check", json!({}))["links"][0]["status"], "stale", "the file has not been read");
    // What it said is what the real call then does.
    let done = run(&mut s, "component.update_links", json!({"realign": "all"}));
    assert_eq!(done["realigned"], dry["realigned"]);
    assert_eq!(done["updated"], dry["updated"]);
    // Without `realign`, `dry_run` reports the update and changes nothing too.
    let (dir2, file2, mut other, component2) = linked("dry-run-update", &V1);
    change(&dir2, &file2, |p| boxes(p, &[("Plate", 12, 0, "Steel"), ("Lid", 20, 50, "Aluminum")]));
    let volumes = bodies_of(&other, component2);
    let dry = run(&mut other, "component.update_links", json!({"dry_run": true}));
    assert_eq!((dry["dry_run"].as_bool(), &dry["updated"]), (Some(true), &json!(["Sub"])), "{dry}");
    assert!(dry.get("realigned").is_none(), "{dry}");
    assert_eq!(bodies_of(&other, component2), volumes);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(dir2);
}

#[test]
fn bodies_that_geometry_cannot_tell_apart_are_refused_and_keep_their_names() {
    let dir = folder("ambiguous");
    let file = dir.join("child.sc");
    twins(&file, "A", "B");
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}))["component"].as_u64().unwrap();
    assert_eq!(names_of(&s, component), ["A", "B"]);
    change(&dir, &file, |p| twins(p, "C", "D"));
    let checked = run(&mut s, "component.links_check", json!({}));
    let drift = checked["links"][0]["bodies"].as_array().unwrap();
    assert_eq!(drift.len(), 2, "{checked}");
    assert!(drift.iter().all(|d| d["differs"] == json!(["ambiguous"]) && d["matched_by"].is_null()), "{checked}");
    let updated = run(&mut s, "component.update_links", json!({"realign": "all"}));
    let refused = updated["refused"].as_array().unwrap_or_else(|| panic!("{updated}"));
    assert!(!refused.is_empty(), "{updated}");
    assert!(refused.iter().all(|r| r["component"] == component && r["reason"].as_str().is_some_and(|why| why.contains("fit several"))), "{updated}");
    assert!(!kinds(&updated).iter().any(|k| k == "name" || k == "identity"), "{updated}");
    assert_eq!(names_of(&s, component), ["A", "B"], "nothing says which twin is which, so the names stay");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn update_links_without_realign_replies_and_names_as_it_always_did() {
    let (dir_a, file_a, mut plain, component) = linked("unchanged-a", &V1);
    let (dir_b, file_b, mut explicit, component_b) = linked("unchanged-b", &V1);
    for (dir, file) in [(&dir_a, &file_a), (&dir_b, &file_b)] {
        change(dir, file, |p| boxes(p, &[("Base", 10, 0, "Brass"), ("Lid", 20, 50, "Aluminum")]));
    }
    let first = run(&mut plain, "component.update_links", json!({}));
    let second = run(&mut explicit, "component.update_links", json!({"dry_run": false}));
    assert_eq!(first, second);
    let mut keys: Vec<&str> = first.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["failed", "unchanged", "updated", "warnings"], "{first}");
    assert_eq!(first["updated"], json!(["Sub"]), "{first}");
    // Without `realign`, upstream's source-name matching treats a renamed/replaced source body
    // (`Plate` -> `Base`) as a new body taking its new source name (`Base`) and material (`Brass`),
    // while pruning `Plate` (#25152 / #25332).
    assert_eq!(names_of(&plain, component), ["Base", "Lid"]);
    assert_eq!(plain.doc.body_material("Base"), "Brass");
    assert_eq!(names_of(&explicit, component_b), ["Base", "Lid"]);
    let _ = std::fs::remove_dir_all(dir_a);
    let _ = std::fs::remove_dir_all(dir_b);
}

#[test]
fn realign_and_dry_run_take_only_what_they_name() {
    let (dir, _, mut s, _) = linked("bad-keys", &V1);
    assert!(s.execute("component.update_links", &json!({"realign": "everything"})).is_err());
    assert!(s.execute("component.update_links", &json!({"realign": 3})).is_err());
    assert!(s.execute("component.update_links", &json!({"dry_run": "yes"})).is_err());
    // Null is the same as leaving them out.
    let reply = run(&mut s, "component.update_links", json!({"realign": null, "dry_run": null}));
    assert_eq!(reply["unchanged"], json!(["Sub"]), "{reply}");
    assert!(reply.get("dry_run").is_none(), "{reply}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_names_resolves_a_swap_of_names() {
    let (dir, _, mut s, component) = linked("swap", &V1);
    // This design swapped the names of the two bodies, through a third.
    run(&mut s, "body.rename", json!({"body": "Plate", "name": "Tmp"}));
    run(&mut s, "body.rename", json!({"body": "Lid", "name": "Plate"}));
    run(&mut s, "body.rename", json!({"body": "Tmp", "name": "Lid"}));
    let want = [("Lid", (1000, "Steel")), ("Plate", (8000, "Aluminum"))];
    assert_eq!(bodies_of(&s, component), BTreeMap::from(want.map(|(n, (v, m))| (n.to_string(), (v, m.to_string())))));
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    assert_eq!(kinds(&updated).iter().filter(|k| *k == "name").count(), 2, "{updated}");
    let want = [("Lid", (8000, "Aluminum")), ("Plate", (1000, "Steel"))];
    assert_eq!(bodies_of(&s, component), BTreeMap::from(want.map(|(n, (v, m))| (n.to_string(), (v, m.to_string())))), "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ambiguity_report_caps_named_candidates_on_large_twin_links() {
    let dir = folder("ambiguous-cap");
    let file = dir.join("child.sc");
    let build = |path: &Path, prefix: &str| {
        let mut c = Session::default();
        for i in 1..=12 {
            let name = format!("{prefix}{i:02}");
            run(&mut c, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": name, "operation": "new"}));
        }
        run(&mut c, "file.save", json!({"path": path}));
    };
    build(&file, "Old");
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}));
    change(&dir, &file, |p| build(p, "New"));
    let checked = run(&mut s, "component.links_check", json!({}));
    assert!(
        checked["links"][0]["bodies"].as_array().is_some_and(|all| all.iter().any(|b| b["child"].as_str().is_some_and(|s| s.contains("and 4 more")))),
        "expected candidate summary capped at 8 (`and 4 more`) in links_check: {checked}"
    );
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    let refused = updated["refused"].as_array().expect("ambiguous twins refused");
    assert!(!refused.is_empty(), "{updated}");
    assert!(
        refused.iter().any(|r| r["reason"].as_str().is_some_and(|why| why.contains("and 4 more"))),
        "expected candidate summary capped at 8 (`and 4 more`): {updated}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_shape_keeping_its_volume_and_center_reports_geometry_drift() {
    let dir = folder("same-vol-com");
    let file = dir.join("child.sc");
    let save_box = |path: &Path, dims: [f64; 3], corner: [f64; 3]| {
        let mut c = Session::default();
        run(&mut c, "solid.box", json!({"length": dims[0], "width": dims[1], "height": dims[2], "corner": corner, "body_name": "Block"}));
        run(&mut c, "material.assign", json!({"bodies": ["Block"], "material": "Steel"}));
        run(&mut c, "file.save", json!({"path": path}));
    };
    save_box(&file, [10.0, 10.0, 10.0], [-5.0, -5.0, -5.0]);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}));
    // Exact same volume (1000 mm³) and centroid ([0, 0, 0]), but different box proportions.
    change(&dir, &file, |p| save_box(p, [20.0, 10.0, 5.0], [-10.0, -5.0, -2.5]));
    let checked = run(&mut s, "component.links_check", json!({}));
    let link = &checked["links"][0];
    assert_eq!(link["diverged"], json!(["geometry"]), "{checked}");
    assert_eq!(link["bodies"][0]["differs"], json!(["geometry"]), "{checked}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unsettled_twins_stay_refused_on_repeated_updates_even_when_payload_shapes_differ() {
    let dir = folder("unsettled-repeat");
    let file = dir.join("child.sc");
    twins(&file, "TwinA", "TwinB");
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}))["component"].as_u64().unwrap();
    // One twin still matches TwinA/TwinB (ambiguous) and the other becomes an unrelated size (unmatched).
    change(&dir, &file, |p| {
        let mut c = Session::default();
        run(&mut c, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "NewA", "operation": "new"}));
        run(&mut c, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "NewB", "operation": "new"}));
        run(&mut c, "file.save", json!({"path": p}));
    });
    let first = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert!(first["refused"].is_array(), "{first}");
    assert_eq!(names_of(&s, component), ["TwinA", "TwinB"], "{first}");

    // Repeating with the file unchanged must still refuse both unsettled slots.
    let second = run(&mut s, "component.update_links", json!({"realign": "names"}));
    let refused = second["refused"].as_array().expect("unsettled slots must stay refused");
    assert_eq!(refused.len(), 2, "{second}");
    assert!(!kinds(&second).iter().any(|k| k == "name"), "{second}");
    assert_eq!(names_of(&s, component), ["TwinA", "TwinB"], "{second}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_materials_adopts_a_renamed_material_with_the_same_density() {
    let dir = folder("renamed-material");
    let file = dir.join("child.sc");
    defined(&file, "Plate", "Alloy A", 4.2);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}));
    assert_eq!(s.doc.body_material("Plate"), "Alloy A");

    change(&dir, &file, |p| defined(p, "Plate", "Alloy B", 4.2));
    let updated = run(&mut s, "component.update_links", json!({"realign": "materials"}));
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    assert_eq!(s.doc.body_material("Plate"), "Alloy B", "{updated}");
    assert_eq!(run(&mut s, "component.links_check", json!({}))["links"][0]["status"], "clean");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn links_check_reports_unchecked_when_file_digest_is_missing() {
    let (dir, _, mut s, component) = linked("missing-digest", &V1);
    s.doc_mut().links.get_mut(&component).unwrap().file_sha256 = None;
    let checked = run(&mut s, "component.links_check", json!({}));
    assert_eq!(checked["links"][0]["status"], "unchecked", "{checked}");
    assert!(checked["links"][0]["reason"].is_string(), "{checked}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn swap_staging_skips_taken_renaming_temporary_name() {
    let dir = folder("swap-temp-taken");
    let file = dir.join("child.sc");
    boxes(&file, &V1);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Plate (renaming)", "corner": [500, 0, 0]}));
    let component = run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "Plate", "name": "Tmp"}));
    run(&mut s, "body.rename", json!({"body": "Lid", "name": "Plate"}));
    run(&mut s, "body.rename", json!({"body": "Tmp", "name": "Lid"}));
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    assert_eq!(names_of(&s, component), ["Lid", "Plate"], "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_rename_blocked_by_a_body_that_stays_is_refused_not_stepped_aside() {
    let dir = folder("blocked");
    let file = dir.join("child.sc");
    boxes(&file, &V1);
    let mut s = Session::default();
    // This design has a body of its own called `Base`, which stays.
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Base", "corner": [500, 0, 0]}));
    let component = run(&mut s, "component.insert_design", json!({"path": file, "name": "Sub"}))["component"].as_u64().unwrap();
    change(&dir, &file, |p| boxes(p, &[("Base", 10, 0, "Steel"), ("Lid", 20, 50, "Aluminum")]));
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    let refused = updated["refused"].as_array().unwrap_or_else(|| panic!("{updated}"));
    assert!(refused.iter().any(|r| r["reason"].as_str().is_some_and(|why| why.contains("Plate keeps its name instead of Base"))), "{updated}");
    assert!(!kinds(&updated).iter().any(|k| k == "name"), "{updated}");
    assert_eq!(names_of(&s, component), ["Lid", "Plate"]);
    assert!(s.model.state().bodies.iter().any(|b| b.name == "Base" && b.component != component), "the body of this design stays");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_names_follows_a_renamed_body_when_the_child_also_adds_one() {
    let (dir, file, mut s, component) = linked("realign-count", &V1);
    // A material chosen in this design for the body the child is about to rename.
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Brass"}));
    change(&dir, &file, |p| boxes(p, &[("Base", 10, 0, "Steel"), ("Lid", 20, 50, "Aluminum"), ("Extra", 30, 100, "Steel")]));
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    assert_eq!(change_of(&updated, "identity")["matched_by"], "geometry", "{updated}");
    assert_eq!(change_of(&updated, "name")["to"], "Base", "{updated}");
    let want = [("Base", (1000, "Brass")), ("Extra", (27000, "Steel")), ("Lid", (8000, "Aluminum"))];
    assert_eq!(bodies_of(&s, component), BTreeMap::from(want.map(|(n, (v, m))| (n.to_string(), (v, m.to_string())))), "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unsettled_twin_keeps_local_name_material_and_appearance_when_child_adds_a_body() {
    let dir = folder("c1-add-body");
    let file = dir.join("child.sc");
    twins(&file, "TwinA", "TwinB");
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": &file, "name": "Sub"}))["component"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["TwinA"], "material": "Copper"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["TwinA"], "color": "#cc5500"}));

    // First ambiguous update leaves both slots unsettled while source becomes NewA/NewB.
    change(&dir, &file, |p| twins(p, "NewA", "NewB"));
    let first = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert!(first["refused"].is_array(), "{first}");
    assert_eq!(s.doc.body_material("TwinA"), "Copper");
    let kept_look = s.doc.appearances.bodies.get("TwinA").cloned();
    assert!(kept_look.is_some(), "expected custom appearance on TwinA");

    // Child adds an unrelated body; TwinA must still keep its local name, material, and appearance,
    // and remain unsettled so NewA is not silently adopted without human disambiguation.
    change(&dir, &file, |p| {
        let mut c = Session::default();
        run(&mut c, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "NewA", "operation": "new"}));
        run(&mut c, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "NewB", "operation": "new"}));
        run(&mut c, "solid.box", json!({"length": 30, "width": 30, "height": 30, "body_name": "Extra", "corner": [100, 0, 0]}));
        run(&mut c, "material.assign", json!({"bodies": ["Extra"], "material": "Steel"}));
        run(&mut c, "file.save", json!({"path": p}));
    });
    let second = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert!(second["refused"].is_array(), "expected prior unsettled slots to stay refused: {second}");
    assert_eq!(names_of(&s, component), ["Extra", "TwinA", "TwinB"], "{second}");
    assert_eq!(s.doc.body_material("TwinA"), "Copper", "{second}");
    assert_eq!(s.doc.appearances.bodies.get("TwinA"), kept_look.as_ref(), "{second}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unsettled_twins_stay_with_their_solids_and_materials_when_child_reorders_bodies() {
    let dir = folder("c1-swap-order");
    let file = dir.join("child.sc");
    twins(&file, "TwinA", "TwinB");
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": &file, "name": "Sub"}))["component"].as_u64().unwrap();
    run(&mut s, "material.assign", json!({"bodies": ["TwinA"], "material": "Copper"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["TwinA"], "color": "#cc5500"}));

    // v2 has NewA (1000 mm³) and NewB (8000 mm³): ambiguous between TwinA/TwinB and leaves
    // slot 0 = TwinA (NewA, 1000 mm³, Copper) and slot 1 = TwinB (NewB, 8000 mm³): their faces
    // and their place say so, but either twin could have been either.
    change(&dir, &file, |p| boxes(p, &[("NewA", 10, 0, "Steel"), ("NewB", 20, 0, "Aluminum")]));
    let first = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert!(first["refused"].is_array(), "{first}");
    let kept_look = s.doc.appearances.bodies.get("TwinA").cloned();
    assert!(kept_look.is_some());
    assert_eq!(bodies_of(&s, component)["TwinA"].0, 1000);

    // v3 reverses child build order [NewB, NewA]: TwinA (Copper, #cc5500) must follow NewA (1000 mm³).
    change(&dir, &file, |p| boxes(p, &[("NewB", 20, 0, "Aluminum"), ("NewA", 10, 0, "Steel")]));
    let second = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert!(second["refused"].is_array(), "unsettled names must stay refused across reorder: {second}");
    let bodies = bodies_of(&s, component);
    assert_eq!(bodies.get("TwinA"), Some(&(1000, "Copper".to_string())), "TwinA jumped solid or lost material: {second}");
    assert_eq!(bodies.get("TwinB"), Some(&(8000, "Aluminum".to_string())), "{second}");
    assert_eq!(s.doc.appearances.bodies.get("TwinA"), kept_look.as_ref(), "TwinA lost appearance: {second}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pure_addition_does_not_mark_added_body_unsettled_for_later_rename() {
    let dir = folder("d1-pure-addition");
    let file = dir.join("child.sc");
    boxes(&file, &V1);
    let mut s = Session::default();
    // Host already has a local body named `Extra`, forcing the added linked body to take `Extra (2)`.
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Extra", "corner": [500, 0, 0]}));
    let component = run(&mut s, "component.insert_design", json!({"path": &file, "name": "Sub"}))["component"].as_u64().unwrap();

    change(&dir, &file, |p| boxes(p, &[("Plate", 10, 0, "Steel"), ("Lid", 20, 50, "Aluminum"), ("Extra", 30, 100, "Steel")]));
    let added = run(&mut s, "component.update_links", json!({"realign": "names"}));
    // Only the taken name is in the way: the added body is not a doubtful pairing.
    let reason = added["refused"][0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("another body is called `Extra`"), "{added}");
    assert!(names_of(&s, component).contains(&"Extra (2)".to_string()), "{added}");
    assert!(s.doc.links[&component].unsettled.is_empty(), "pure addition must not leave unsettled slots: {:?}", s.doc.links[&component].unsettled);

    run(&mut s, "body.rename", json!({"body": "Extra", "name": "Owned"}));
    let realigned = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert_eq!(realigned["refused"], Value::Null, "{realigned}");
    assert_eq!(names_of(&s, component), ["Extra", "Lid", "Plate"], "{realigned}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn realign_names_accepts_unique_unchanged_lookalike_source_names_locally_renamed() {
    let dir = folder("d2-lookalike-unique");
    let file = dir.join("child.sc");
    twins(&file, "TwinA", "TwinB");
    let mut s = Session::default();
    let component = run(&mut s, "component.insert_design", json!({"path": &file, "name": "Sub"}))["component"].as_u64().unwrap();
    run(&mut s, "body.rename", json!({"body": "TwinA", "name": "Mount"}));
    run(&mut s, "body.rename", json!({"body": "TwinB", "name": "Bracket"}));

    // Re-save with slightly larger identical boxes under the same unique source names.
    change(&dir, &file, |p| {
        let mut c = Session::default();
        for name in ["TwinA", "TwinB"] {
            run(&mut c, "solid.box", json!({"length": 12, "width": 12, "height": 12, "body_name": name, "operation": "new"}));
        }
        run(&mut c, "file.save", json!({"path": p}));
    });
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert_eq!(updated["refused"], Value::Null, "unique unchanged source names must not be refused as lookalikes: {updated}");
    assert_eq!(names_of(&s, component), ["TwinA", "TwinB"], "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unsettled_slots_persist_on_save_reopen_and_remap_or_clear_across_edits() {
    let dir = folder("c3-e-unsettled-roundtrip");
    let child = dir.join("child.sc");
    let other = dir.join("other.sc");
    let asm_dir = dir.join("asm");
    std::fs::create_dir_all(&asm_dir).unwrap();
    let asm = asm_dir.join("asm.sc");
    let asm_left_out = asm_dir.join("asm_left_out.sc");

    twins(&child, "TwinA", "TwinB");
    let mut s = Session::default();
    let comp = run(&mut s, "component.insert_design", json!({"path": &child, "name": "Sub"}))["component"].as_u64().unwrap();
    change(&dir, &child, |p| boxes(p, &[("NewA", 10, 0, "Steel"), ("NewB", 20, 0, "Aluminum")]));
    let first = run(&mut s, "component.update_links", json!({"realign": "names"}));
    assert!(first["refused"].is_array(), "{first}");
    let saved_unsettled = s.doc.links[&comp].unsettled.clone();
    assert_eq!(saved_unsettled.len(), 2, "{saved_unsettled:?}");

    // 1. Format round-trip (`file.save` + `doc.open`): unsettled survives and stays refused.
    run(&mut s, "file.save", json!({"path": &asm}));
    run(&mut s, "file.save", json!({"path": &asm_left_out, "linked_bodies": false}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": &asm}));
    let reopened_comp = *reopened.doc.links.keys().next().unwrap();
    assert_eq!(reopened.doc.links[&reopened_comp].unsettled, saved_unsettled);
    let repeat = run(&mut reopened, "component.update_links", json!({"realign": "names"}));
    assert!(repeat["refused"].is_array(), "{repeat}");

    // 2. Adding a body in front shifts slots during `doc.open` reload (`linked_bodies: false` save),
    // so `unsettled` must remap to [1, 2] instead of flagging the added `Prefix` body at slot 0.
    change(&dir, &child, |p| boxes(p, &[("Prefix", 30, 100, "Brass"), ("NewB", 20, 0, "Aluminum"), ("NewA", 10, 0, "Steel")]));
    let mut reopened_left_out = Session::default();
    run(&mut reopened_left_out, "doc.open", json!({"path": &asm_left_out}));
    let ro_comp = *reopened_left_out.doc.links.keys().next().unwrap();
    assert_eq!(reopened_left_out.doc.links[&ro_comp].unsettled.iter().copied().collect::<Vec<_>>(), vec![1, 2]);
    // Pure change on `Prefix` -> `Lead` is allowed while TwinA/TwinB remain settled-checked.
    change(&dir, &child, |p| boxes(p, &[("Lead", 30, 100, "Brass"), ("NewB", 20, 0, "Aluminum"), ("NewA", 10, 0, "Steel")]));
    let after_prefix_rename = run(&mut reopened_left_out, "component.update_links", json!({"realign": "names"}));
    assert!(names_of(&reopened_left_out, ro_comp).contains(&"Lead".to_string()), "{after_prefix_rename}");

    // 3. Relinking to another file clears old unsettled indices cleanly.
    boxes(&other, &[("Solo", 15, 0, "Steel")]);
    run(&mut reopened, "component.relink", json!({"component": reopened_comp, "path": &other}));
    assert!(reopened.doc.links[&reopened_comp].unsettled.is_empty(), "relink must clear prior unsettled indices");
    boxes(&other, &[("RenamedSolo", 15, 0, "Steel")]);
    let after_relink = run(&mut reopened, "component.update_links", json!({"realign": "names"}));
    assert_eq!(after_relink["refused"], Value::Null, "{after_relink}");
    assert_eq!(names_of(&reopened, reopened_comp), ["RenamedSolo"], "{after_relink}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The design at `path` opened, edited and saved over itself.
fn edited(path: &Path, edit: impl FnOnce(&mut Session)) {
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    edit(&mut s);
    run(&mut s, "file.save", json!({"path": path}));
}

/// A session that links `Plate`, `Lid` and `Post`, has made `Plate` of copper and cut a hole in it.
fn with_a_hole(case: &str) -> (PathBuf, PathBuf, Session, u64) {
    let (dir, file, mut s, component) = linked(case, &[("Plate", 10, 0, "Steel"), ("Lid", 20, 50, "Aluminum"), ("Post", 30, 100, "Brass")]);
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Copper"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 99, "corner": [1, 1, -1], "operation": "cut", "targets": ["Plate"]}));
    assert_eq!(bodies_of(&s, component)["Plate"], (960, "Copper".to_string()));
    (dir, file, s, component)
}

fn new_box(s: &mut Session, name: &str, size: u32, x: u32) {
    run(s, "solid.box", json!({"length": size, "width": size, "height": size, "body_name": name, "corner": [x, 0, 0], "operation": "new"}));
    run(s, "material.assign", json!({"bodies": [name], "material": "Steel"}));
}

fn want<const N: usize>(bodies: [(&str, i64, &str); N]) -> BTreeMap<String, (i64, String)> {
    bodies.into_iter().map(|(name, volume, material)| (name.to_string(), (volume, material.to_string()))).collect()
}

#[test]
fn realign_names_gives_a_new_body_nothing_of_a_deleted_one() {
    // The new body elsewhere, then in the place of the deleted one, where the hole would cut it.
    for (case, size, x) in [("deleted-elsewhere", 16, 200), ("deleted-in-place", 11, 0)] {
        let (dir, file, mut s, component) = with_a_hole(case);
        edited(&file, |c| {
            let first = c.doc.features[0].id;
            run(c, "timeline.delete", json!({"feature": first}));
            new_box(c, "New", size, x);
        });
        let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
        let volume = i64::from(size).pow(3);
        assert_eq!(
            bodies_of(&s, component),
            want([("Lid", 8000, "Aluminum"), ("New", volume, "Steel"), ("Post", 27000, "Brass")]),
            "{case}: {updated}"
        );
        assert!(!s.doc.materials.contains_key("Plate"), "{case}");
        let lost = |w: &Value| w.as_str().is_some_and(|w| w.contains("`Plate`") && w.contains("material"));
        assert!(updated["warnings"].as_array().unwrap().iter().any(lost), "{case}: the lost material is told: {updated}");
        let refused = &updated["refused"][0];
        assert!(refused["reason"].as_str().unwrap().contains("Plate is taken as deleted and New as new"), "{case}: {updated}");
        assert!(s.doc.links[&component].unsettled.is_empty(), "{case}");
        // Nothing is left to tell the next time.
        let again = run(&mut s, "component.update_links", json!({"realign": "names"}));
        assert_eq!((&again["refused"], &again["realigned"]), (&Value::Null, &Value::Null), "{case}: {again}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn realign_names_follows_a_body_renamed_and_resized_while_another_is_added() {
    let (dir, file, mut s, component) = with_a_hole("renamed-resized");
    edited(&file, |c| {
        let first = c.doc.features[0].id;
        run(c, "body.rename", json!({"body": "Plate", "name": "Base"}));
        run(c, "timeline.edit", json!({"feature": first, "set": {"length": 12, "width": 12, "height": 12}}));
        new_box(c, "Extra", 16, 200);
    });
    let updated = run(&mut s, "component.update_links", json!({"realign": "names"}));
    let bodies = [("Base", 12 * 12 * 12 - 2 * 2 * 12, "Copper"), ("Extra", 4096, "Steel"), ("Lid", 8000, "Aluminum"), ("Post", 27000, "Brass")];
    assert_eq!(bodies_of(&s, component), want(bodies), "{updated}");
    assert_eq!(updated["warnings"], json!([]), "{updated}");
    assert_eq!(updated["refused"], Value::Null, "{updated}");
    let followed = change_of(&updated, "identity");
    assert_eq!((&followed["from"], &followed["to"], &followed["matched_by"]), (&json!("Plate"), &json!("Base"), &json!("faces")), "{updated}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Deleting the first of four same-named bodies passes its name on (`Pin (2)` is `Pin` then): with
/// `realign: names` too, a material stays on the body it was given to, as without.
#[test]
fn realign_names_does_not_follow_a_number_that_passed_to_another_body() {
    for realign in [Value::Null, json!("names")] {
        let (dir, file, mut s, component) =
            linked("pins", &[("Pin", 10, 0, "Steel"), ("Pin", 20, 50, "Steel"), ("Pin", 30, 100, "Steel"), ("Pin", 40, 150, "Steel")]);
        let third = bodies_of(&s, component).into_iter().find(|(_, (volume, _))| *volume == 27000).map(|(name, _)| name).unwrap();
        run(&mut s, "material.assign", json!({"bodies": [third], "material": "Copper"}));
        edited(&file, |c| {
            let first = c.doc.features[0].id;
            run(c, "timeline.delete", json!({"feature": first}));
        });
        let updated = run(&mut s, "component.update_links", json!({"realign": realign}));
        let copper: Vec<i64> =
            bodies_of(&s, component).into_values().filter(|(_, material)| material == "Copper").map(|(volume, _)| volume).collect();
        assert_eq!(copper, [27000], "realign {realign}: {updated}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn links_check_reads_a_file_once_for_all_its_components() {
    let (dir, file, mut s, _) = linked("shared-file", &V1);
    for name in ["Sub2", "Sub3"] {
        run(&mut s, "component.insert_design", json!({"path": file, "name": name}));
    }
    let mut calls = |params: Value| {
        let before = solidcraft_io::vfs::file_calls();
        let checked = run(&mut s, "component.links_check", params);
        (solidcraft_io::vfs::file_calls() - before, checked["links"].as_array().map(Vec::len))
    };
    // The counts rest on the file's digest staying in the cache; a save in another test can drop it (#37675).
    let _digest_guard = super::FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    calls(json!({}));
    let (one, three) = (calls(json!({"component": "Sub"})), calls(json!({})));
    assert_eq!((one.1, three.1), (Some(1), Some(3)));
    assert!(one.0 > 0, "the check reads the file");
    assert_eq!(one.0, three.0, "three components read their one file as often as one does");
    let _ = std::fs::remove_dir_all(dir);
}
