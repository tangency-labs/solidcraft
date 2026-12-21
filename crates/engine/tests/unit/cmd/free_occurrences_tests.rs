//! `inspect.free_occurrences`: the occurrences the joints leave free, their nearest neighbour,
//! and the library fasteners no joint seats (#24111).

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The id of the first occurrence of the component `name`.
fn occ(s: &Session, name: &str) -> u64 {
    let c = s.doc.find_component(name).unwrap_or(0);
    s.doc.occurrence_of(c).map(|o| o.id).unwrap_or(0)
}

/// A component `name` holding one box, free at first.
fn part(s: &mut Session, name: &str, size: [f64; 3], corner: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
    run(s, "component.activate", json!({"component": "root"}));
}

/// A library hex nut named `name`, its seat at `point`.
fn nut(s: &mut Session, name: &str, point: [f64; 3]) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "parts.insert", json!({"family": "hex_nut", "size": "M8", "name": name, "point": point}));
    run(s, "component.activate", json!({"component": "root"}));
}

fn by_name<'a>(reply: &'a Value, name: &str) -> &'a Value {
    reply["occurrences"].as_array().and_then(|l| l.iter().find(|o| o["name"] == name)).unwrap_or_else(|| panic!("{name} is not listed: {reply}"))
}

/// A grounded base, a part held rigidly, a loose part, a nut lying on the base with no joint and
/// a nut with a revolute joint to the base.
fn assembly() -> Session {
    let mut s = crate::session();
    part(&mut s, "Base", [100.0, 100.0, 10.0], [0.0, 0.0, 0.0]);
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    part(&mut s, "Bracket", [10.0, 10.0, 10.0], [20.0, 20.0, 10.0]);
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "Base", "b": "Bracket"}));
    part(&mut s, "Loose", [10.0, 10.0, 10.0], [130.0, 20.0, 0.0]);
    // The nuts sit half a millimetre into the base: in contact whichever way the part's z runs.
    nut(&mut s, "Nut free", [50.0, 50.0, 9.5]);
    nut(&mut s, "Nut seated", [80.0, 80.0, 9.5]);
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Base", "b": "Nut seated"}));
    s
}

#[test]
fn free_parts_and_unseated_fasteners_are_listed() {
    let mut s = assembly();
    let before = s.doc.clone();
    let r = run(&mut s, "inspect.free_occurrences", json!({}));
    assert_eq!(s.doc, before, "it only reads");

    let names: Vec<&str> = r["occurrences"].as_array().unwrap().iter().filter_map(|o| o["name"].as_str()).collect();
    assert_eq!(names.len(), 3, "{r}");
    assert!(!names.contains(&"Base:1") && !names.contains(&"Bracket:1"), "the grounded base and the rigidly held part are not free: {r}");

    let loose = by_name(&r, "Loose:1");
    assert_eq!(loose["dof"], 6, "{r}");
    assert_eq!(loose["joints"], 0, "{r}");
    assert_eq!(loose["is_fastener"], false, "{r}");
    assert_eq!(loose["unseated_fastener"], false, "{r}");
    let near = &loose["nearest_neighbor"];
    assert_eq!(near["name"], "Base:1", "{r}");
    assert_eq!(near["occurrence"], json!(occ(&s, "Base")), "{r}");
    assert!((near["distance_mm"].as_f64().unwrap() - 30.0).abs() < 1e-3, "{r}");
    assert_eq!(near["touching"], false, "{r}");

    let free = by_name(&r, "Nut free:1");
    assert_eq!(free["dof"], 6, "{r}");
    assert_eq!(free["joints"], 0, "{r}");
    assert_eq!(free["is_fastener"], true, "{r}");
    assert_eq!(free["nearest_neighbor"]["name"], "Base:1", "{r}");
    assert_eq!(free["nearest_neighbor"]["touching"], true, "{r}");
    assert_eq!(free["unseated_fastener"], true, "{r}");

    let seated = by_name(&r, "Nut seated:1");
    assert_eq!(seated["dof"], 1, "{r}");
    assert_eq!(seated["joints"], 1, "{r}");
    assert_eq!(seated["is_fastener"], true, "{r}");
    assert_eq!(seated["nearest_neighbor"]["name"], "Base:1", "{r}");
    assert_eq!(seated["unseated_fastener"], false, "a joint to the part it touches seats it: {r}");

    assert_eq!(r["summary"], json!({"free": 3, "unseated_fasteners": 1}), "{r}");
}

/// A nut jointed to a washer, touching both the washer and the base: the joint to the washer
/// seats it, though the nearest body may be the base.
#[test]
fn a_joint_to_a_touching_washer_seats_the_fastener() {
    let mut s = assembly();
    part(&mut s, "Washer", [20.0, 20.0, 1.0], [10.0, 70.0, 9.5]);
    nut(&mut s, "Nut on washer", [20.0, 80.0, 9.5]);
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": "Washer", "b": "Nut on washer"}));
    let r = run(&mut s, "inspect.free_occurrences", json!({"occurrences": ["Nut on washer"]}));
    let n = by_name(&r, "Nut on washer:1");
    assert_eq!(n["is_fastener"], true, "{r}");
    assert_eq!(n["joints"], 1, "{r}");
    assert_eq!(n["nearest_neighbor"]["touching"], true, "{r}");
    assert_eq!(n["unseated_fastener"], false, "{r}");
}

#[test]
fn occurrences_narrows_the_list() {
    let mut s = assembly();
    let r = run(&mut s, "inspect.free_occurrences", json!({"occurrences": ["Loose", "Bracket"]}));
    assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["occurrences"][0]["name"], "Loose:1", "{r}");
    assert_eq!(r["summary"], json!({"free": 1, "unseated_fasteners": 0}), "{r}");
    let e = s.execute("inspect.free_occurrences", &json!({"occurrences": ["Nowhere"]})).unwrap_err().to_string();
    assert!(e.contains("Nowhere"), "{e}");
}

#[test]
fn a_design_with_nothing_free_lists_nothing() {
    let mut s = crate::session();
    let r = run(&mut s, "inspect.free_occurrences", json!({}));
    assert_eq!(r["occurrences"], json!([]), "{r}");
    assert_eq!(r["summary"], json!({"free": 0, "unseated_fasteners": 0}), "{r}");
}

fn listed(reply: &Value, key: &str) -> Vec<u64> {
    reply[key].as_array().map(|l| l.iter().filter_map(|o| o["occurrence"].as_u64()).collect()).unwrap_or_default()
}

/// A mirror image that follows its source inherits its source's DOF: mirroring the rigidly held
/// bracket leaves the image with dof 0 (neither free nor driven, matching pattern copies of a
/// held part, #34530), while mirroring a free part lists the image apart under `driven`, not as
/// free.
#[test]
fn a_mirror_image_that_follows_its_source_is_driven_not_free() {
    let mut s = assembly();
    let before = run(&mut s, "inspect.free_occurrences", json!({}));
    assert!(before.get("driven").is_none(), "nothing follows another yet: {before}");

    // Mirror of rigidly held Bracket (dof 0): inherits dof 0, so neither free nor driven.
    let r = run(&mut s, "component.mirror", json!({"components": ["Bracket"], "plane": "YZ"}));
    let held_image = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let r = run(&mut s, "inspect.free_occurrences", json!({}));
    assert!(!listed(&r, "occurrences").contains(&held_image), "held mirror image is not free: {r}");
    assert!(r.get("driven").is_none(), "held mirror image has dof 0, so not driven-free: {r}");
    assert_eq!(r["summary"], before["summary"], "the held image adds nothing free: {r}");

    // Mirror of free Loose (dof 6): inherits dof 6 > 0, so listed under driven, not free.
    let r = run(&mut s, "component.mirror", json!({"components": ["Loose"], "plane": "YZ"}));
    let image = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let name = s.doc.occurrences.iter().find(|o| o.id == image).map(|o| o.name.clone()).unwrap();

    let r = run(&mut s, "inspect.free_occurrences", json!({}));
    assert!(!listed(&r, "occurrences").contains(&image), "the mirror image is not free: {r}");
    assert_eq!(r["summary"], before["summary"], "the image adds nothing free: {r}");
    assert_eq!(
        r["driven"],
        json!([{"occurrence": image, "name": name, "follows": occ(&s, "Loose"), "follows_name": "Loose:1", "by": "mirror"}]),
        "{r}"
    );
    // Asked for by name, it is still apart.
    let r = run(&mut s, "inspect.free_occurrences", json!({"occurrences": [image]}));
    assert_eq!(r["occurrences"], json!([]), "{r}");
    assert_eq!(listed(&r, "driven"), vec![image], "{r}");
}

/// The copies of a component pattern move with their seed: only the seed is free.
#[test]
fn pattern_copies_follow_their_seed_and_are_not_free() {
    let mut s = assembly();
    let before = run(&mut s, "inspect.free_occurrences", json!({}));
    let loose = occ(&s, "Loose");
    let r = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Loose"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20}));
    let copies: Vec<u64> = r["occurrences"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert_eq!(copies.len(), 2, "{r}");

    let r = run(&mut s, "inspect.free_occurrences", json!({}));
    let free = listed(&r, "occurrences");
    assert!(free.contains(&loose), "{r}");
    assert!(copies.iter().all(|c| !free.contains(c)), "the pattern's copies are not free: {r}");
    assert_eq!(r["summary"], before["summary"], "{r}");
    let mut driven = listed(&r, "driven");
    driven.sort_unstable();
    assert_eq!(driven, copies, "{r}");
    for d in r["driven"].as_array().unwrap() {
        assert_eq!(d["follows"], json!(loose), "{r}");
        assert_eq!(d["follows_name"], "Loose:1", "{r}");
        assert_eq!(d["by"], "pattern", "{r}");
    }
}
