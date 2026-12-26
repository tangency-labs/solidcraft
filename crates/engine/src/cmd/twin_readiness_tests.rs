//! `inspect.twin_readiness`: a complete twin is ready, and each failure category (mass, free
//! occurrences, joint completeness, motion link hints, hidden child joints, link health) shows
//! on its own. Linked files are built as the component link tests build them: a part saved by a
//! session of its own, then inserted with `component.insert_design`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use solidcraft_doc::PhysicalOverride;
use solidcraft_doc::joints::MotionLink;

use super::{LIMITS, Limits, report};
use crate::Session;
use crate::schema::twin_readiness::TwinReadinessParams;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn readiness(s: &mut Session) -> Value {
    run(s, "inspect.twin_readiness", json!({}))
}

/// The kinds of the issues of one category, in the list's order.
fn kinds(r: &Value, category: &str) -> Vec<String> {
    r["issues"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["category"] == category)
        .filter_map(|i| i["kind"].as_str().map(str::to_string))
        .collect()
}

/// The issue of `kind`, which must be there once.
fn issue<'a>(r: &'a Value, kind: &str) -> &'a Value {
    let found: Vec<&Value> = r["issues"].as_array().into_iter().flatten().filter(|i| i["kind"] == kind).collect();
    assert_eq!(found.len(), 1, "{kind} in {r}");
    found.first().copied().unwrap_or(&Value::Null)
}

/// A 10 mm cube in a new component of its own, not grounded; its body is `<name>Body`, in `material`.
fn part(s: &mut Session, name: &str, corner: [f64; 3], material: &str) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": false}));
    let body = format!("{name}Body");
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "body_name": body}));
    run(s, "material.assign", json!({"bodies": [body], "material": material}));
}

fn occurrence(s: &Session, component: &str) -> u64 {
    let c = s.doc.find_component(component).unwrap_or(0);
    s.doc.occurrence_of(c).map(|o| o.id).unwrap_or(0)
}

fn ground(s: &mut Session, component: &str) {
    let o = occurrence(s, component);
    run(s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
}

/// A joint between two parts as they are, at a world point with its z along `z`.
fn pin(s: &mut Session, kind: &str, name: &str, a: &str, b: &str, at: [f64; 3], z: [f64; 3]) {
    let end = |o: &str| json!({"occurrence": o, "point": at, "z": z});
    run(s, "joint.create", json!({"type": kind, "a": end(a), "b": end(b), "flip": true, "name": name}));
}

fn limit(s: &mut Session, joint: &str, min: f64, max: f64) {
    run(s, "joint.limits", json!({"joint": joint, "index": 0, "min": min, "max": max}));
}

fn dynamics(s: &mut Session, joint: &str) {
    run(s, "joint.dynamics", json!({"joint": joint, "index": 0, "effort": 5, "velocity": 2}));
}

fn joint_id(s: &Session, name: &str) -> u64 {
    s.doc.assembly.joints.iter().find(|j| j.name == name).map(|j| j.id).unwrap_or(0)
}

/// A grounded base and an arm of `arm_material` on a revolute joint "Hinge", with no limits or
/// dynamics yet.
fn bare_twin(arm_material: &str) -> Session {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0], "Steel");
    part(&mut s, "Arm", [20.0, 0.0, 0.0], arm_material);
    ground(&mut s, "Base");
    pin(&mut s, "revolute", "Hinge", "Base", "Arm", [15.0, 5.0, 0.0], [0.0, 0.0, 1.0]);
    s
}

/// The same with the hinge limited and its dynamics given: nothing is left to report.
fn twin(arm_material: &str) -> Session {
    let mut s = bare_twin(arm_material);
    limit(&mut s, "Hinge", -90.0, 90.0);
    dynamics(&mut s, "Hinge");
    s
}

fn params() -> TwinReadinessParams {
    serde_json::from_value(json!({})).unwrap()
}

#[test]
fn a_complete_twin_is_ready() {
    let mut s = twin("Steel");
    let r = readiness(&mut s);
    assert_eq!(r["ready"], true, "{r}");
    assert_eq!(r["schema_version"], 1, "{r}");
    assert_eq!(r["issues"], json!([]), "{r}");
    assert_eq!(r["caps"], json!([]), "{r}");
    assert_eq!(r["counts"], json!({"errors": 0, "warnings": 0, "hints": 0}), "{r}");
    let levels = r["levels"].as_array().unwrap();
    assert_eq!(levels.len(), 1, "{r}");
    let root = &levels[0];
    assert_eq!((root["component"].clone(), root["depth"].clone(), root["ready"].clone()), (json!(0), json!(0), json!(true)), "{r}");
    assert_eq!((root["mass"]["reliable_bodies"].clone(), root["mass"]["doubtful_bodies"].clone()), (json!(2), json!(0)), "{r}");
    assert_eq!(root["motion"]["occurrences"], 2, "{r}");
    assert_eq!(root["motion"]["moving_joints"], 1, "{r}");
    assert_eq!(root["motion"]["unconstrained_occurrences"], 0, "{r}");
    // It changes nothing.
    let before = s.doc.clone();
    readiness(&mut s);
    assert_eq!(s.doc, before);
}

#[test]
fn a_default_material_makes_a_body_doubtful_and_an_override_makes_it_reliable() {
    let mut s = twin("Default");
    let r = readiness(&mut s);
    assert_eq!(r["ready"], false, "{r}");
    assert_eq!(kinds(&r, "mass"), ["doubtful_mass"], "{r}");
    assert_eq!(kinds(&r, "motion"), Vec::<String>::new(), "{r}");
    assert_eq!(kinds(&r, "links"), Vec::<String>::new(), "{r}");
    let i = issue(&r, "doubtful_mass");
    assert_eq!((i["severity"].clone(), i["priority"].clone()), (json!("warning"), json!(1)), "{r}");
    assert!(i["where"]["body"].as_str().unwrap().contains("ArmBody"), "{r}");
    assert_eq!(i["where"]["occurrence"], occurrence(&s, "Arm"), "{r}");
    assert_eq!((i["where"]["level"].clone(), r["levels"][0]["mass"]["doubtful_bodies"].clone()), (json!(0), json!(1)), "{r}");
    assert_eq!(r["levels"][0]["mass"]["reliable_bodies"], 1, "{r}");
    assert_eq!(r["levels"][0]["ready"], false, "{r}");

    // A physical override stands in for the density.
    let arm = s.doc.find_component("Arm").unwrap_or(0);
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == arm) {
        c.physical_override = Some(PhysicalOverride { mass: 2.0, com: None, inertia: None });
    }
    let r = readiness(&mut s);
    assert_eq!(r["ready"], true, "{r}");
    assert_eq!(r["levels"][0]["mass"]["reliable_bodies"], 2, "{r}");

    // And so does a material.
    let mut s = twin("Default");
    run(&mut s, "material.assign", json!({"bodies": ["ArmBody"], "material": "Brass"}));
    assert_eq!(readiness(&mut s)["ready"], true);
}

#[test]
fn an_occurrence_nothing_holds_is_an_error() {
    let mut s = twin("Steel");
    part(&mut s, "Loose", [60.0, 0.0, 0.0], "Steel");
    let r = readiness(&mut s);
    assert_eq!(r["ready"], false, "{r}");
    assert_eq!(kinds(&r, "motion"), ["unconstrained_occurrence"], "{r}");
    assert_eq!(kinds(&r, "mass"), Vec::<String>::new(), "{r}");
    let i = issue(&r, "unconstrained_occurrence");
    assert_eq!(i["severity"], "error", "{r}");
    assert_eq!(i["where"]["occurrence"], occurrence(&s, "Loose"), "{r}");
    assert_eq!(r["levels"][0]["motion"]["unconstrained_occurrences"], 1, "{r}");
    assert_eq!(r["counts"]["errors"], 1, "{r}");
    // Grounding it holds it.
    ground(&mut s, "Loose");
    assert_eq!(readiness(&mut s)["ready"], true);
}

#[test]
fn parts_joined_to_each_other_but_to_nothing_grounded_float() {
    let mut s = Session::default();
    part(&mut s, "A", [0.0, 0.0, 0.0], "Steel");
    part(&mut s, "B", [20.0, 0.0, 0.0], "Steel");
    pin(&mut s, "revolute", "Pin", "A", "B", [15.0, 5.0, 0.0], [0.0, 0.0, 1.0]);
    limit(&mut s, "Pin", -90.0, 90.0);
    dynamics(&mut s, "Pin");
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "motion"), ["floating_group"], "{r}");
    assert_eq!(issue(&r, "floating_group")["severity"], "error", "{r}");
    assert_eq!(r["ready"], false, "{r}");
    ground(&mut s, "A");
    assert_eq!(readiness(&mut s)["ready"], true);
}

#[test]
fn a_part_held_only_by_a_relation_has_freedom_left() {
    let mut s = twin("Steel");
    part(&mut s, "Plate", [40.0, 0.0, 0.0], "Steel");
    pin(&mut s, "parallel", "Align", "Base", "Plate", [45.0, 5.0, 0.0], [0.0, 0.0, 1.0]);
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "motion"), ["underconstrained_occurrence"], "{r}");
    let i = issue(&r, "underconstrained_occurrence");
    assert_eq!((i["severity"].clone(), i["where"]["occurrence"].clone()), (json!("warning"), json!(occurrence(&s, "Plate"))), "{r}");
    assert_eq!(r["ready"], false, "{r}");
}

#[test]
fn a_moving_joint_without_limits_or_dynamics_is_reported_by_what_it_lacks() {
    let mut s = bare_twin("Steel");
    let r = readiness(&mut s);
    // Missing dynamics is a warning; a turning joint without limits may be meant to turn on, so a hint.
    assert_eq!(kinds(&r, "motion"), ["missing_dynamics", "missing_limits"], "{r}");
    assert_eq!(issue(&r, "missing_dynamics")["severity"], "warning", "{r}");
    assert_eq!(issue(&r, "missing_limits")["severity"], "hint", "{r}");
    assert_eq!(issue(&r, "missing_dynamics")["where"]["joint"], joint_id(&s, "Hinge"), "{r}");
    assert!(issue(&r, "missing_dynamics")["what"].as_str().unwrap().contains("angle"), "{r}");
    assert_eq!(r["ready"], false, "{r}");
    let motion = &r["levels"][0]["motion"];
    assert_eq!(
        (motion["moving_joints"].clone(), motion["joints_missing_limits"].clone(), motion["joints_missing_dynamics"].clone()),
        (json!(1), json!(1), json!(1))
    );

    // Effort alone is not enough: the simulator reads effort and velocity.
    run(&mut s, "joint.dynamics", json!({"joint": "Hinge", "index": 0, "effort": 5}));
    assert_eq!(kinds(&readiness(&mut s), "motion"), ["missing_dynamics", "missing_limits"]);

    // With the dynamics given, the limits are only a hint and the twin is ready.
    dynamics(&mut s, "Hinge");
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "motion"), ["missing_limits"], "{r}");
    assert_eq!((r["ready"].clone(), r["counts"]["hints"].clone()), (json!(true), json!(1)), "{r}");
    limit(&mut s, "Hinge", -90.0, 90.0);
    assert_eq!(readiness(&mut s)["issues"], json!([]));
}

#[test]
fn a_slider_without_limits_is_a_warning() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0], "Steel");
    part(&mut s, "Carriage", [20.0, 0.0, 0.0], "Steel");
    ground(&mut s, "Base");
    pin(&mut s, "slider", "Rail", "Base", "Carriage", [15.0, 5.0, 5.0], [1.0, 0.0, 0.0]);
    dynamics(&mut s, "Rail");
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "motion"), ["missing_limits"], "{r}");
    assert_eq!(issue(&r, "missing_limits")["severity"], "warning", "{r}");
    assert_eq!(r["ready"], false, "{r}");
    limit(&mut s, "Rail", 0.0, 30.0);
    assert_eq!(readiness(&mut s)["ready"], true);
}

#[test]
fn an_unlinked_turn_and_slide_on_one_part_is_a_hint_until_a_motion_link_joins_them() {
    let mut s = twin("Steel");
    part(&mut s, "Slide", [40.0, 0.0, 0.0], "Steel");
    // On the same base as the hinge, moving a part of its own: a pinion and a rack, say.
    pin(&mut s, "slider", "Rail", "Base", "Slide", [45.0, 5.0, 5.0], [1.0, 0.0, 0.0]);
    limit(&mut s, "Rail", 0.0, 30.0);
    dynamics(&mut s, "Rail");
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "motion"), ["missing_motion_link"], "{r}");
    let i = issue(&r, "missing_motion_link");
    assert_eq!(i["severity"], "hint", "{r}");
    assert_eq!((i["where"]["joint"].clone(), i["where"]["occurrence"].clone()), (json!(joint_id(&s, "Hinge")), json!(occurrence(&s, "Arm"))), "{r}");
    // A hint does not stop the twin.
    assert_eq!(r["ready"], true, "{r}");
    assert_eq!(r["levels"][0]["motion"]["motion_link_hints"], 1, "{r}");

    let (a, b) = (joint_id(&s, "Hinge"), joint_id(&s, "Rail"));
    s.doc_mut().assembly.links.push(MotionLink {
        a,
        ia: 0,
        b,
        ib: 0,
        ratio: 1.0,
        offset: 0.0,
        coupling: None,
        lift: Vec::new(),
        carried_cam: false,
        offset_expr: None,
    });
    let r = readiness(&mut s);
    assert_eq!(r["issues"], json!([]), "{r}");
}

#[test]
fn levels_are_reported_per_sub_assembly_and_can_be_narrowed() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Sub", "grounded": true}));
    run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "InnerBody"}));
    let r = readiness(&mut s);
    let sub = s.doc.find_component("Sub").unwrap();
    let rows: Vec<(u64, u64)> =
        r["levels"].as_array().unwrap().iter().map(|l| (l["component"].as_u64().unwrap(), l["depth"].as_u64().unwrap())).collect();
    assert_eq!(rows, [(0, 0), (sub, 1)], "{r}");
    assert_eq!(r["levels"][1]["path"], "Sub", "{r}");
    // The Default-material body sits in the sub-assembly, so that level is the one that is not ready.
    let i = issue(&r, "doubtful_mass");
    assert_eq!((i["where"]["level"].clone(), i["where"]["level_name"].clone()), (json!(sub), json!("Sub")), "{r}");
    assert_eq!((r["levels"][0]["ready"].clone(), r["levels"][1]["ready"].clone()), (json!(true), json!(false)), "{r}");

    let one = run(&mut s, "inspect.twin_readiness", json!({"levels": 1}));
    assert_eq!(one["levels"].as_array().map(Vec::len), Some(1), "{one}");
    assert_eq!(kinds(&one, "mass"), Vec::<String>::new(), "{one}");
    let below = run(&mut s, "inspect.twin_readiness", json!({"component": "Sub"}));
    assert_eq!(below["component"], sub, "{below}");
    assert_eq!(below["levels"][0]["component"], sub, "{below}");
    assert_eq!(kinds(&below, "mass"), ["doubtful_mass"], "{below}");
    let by_id = run(&mut s, "inspect.twin_readiness", json!({"component": sub, "levels": 1}));
    assert_eq!(by_id["levels"].as_array().map(Vec::len), Some(1), "{by_id}");

    for bad in [json!({"levels": 0}), json!({"levels": 65}), json!({"component": "NoSuchPart"}), json!({"levels": "all"})] {
        assert!(s.execute("inspect.twin_readiness", &bad).is_err(), "{bad}");
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-twin-readiness-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A design file of one plate `length` long of `material`, or of a grounded part and a turning
/// one on a revolute joint.
fn save_plate(path: &Path, length: f64, material: &str) {
    let mut c = Session::default();
    run(&mut c, "solid.box", json!({"length": length, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut c, "material.assign", json!({"bodies": ["Plate"], "material": material}));
    run(&mut c, "file.save", json!({"path": path}));
}

/// A grounded part and an arm on a limited, dynamic hinge, in the Default material so that no
/// material of the file differs from what a copy of it holds.
fn save_mechanism(path: &Path) {
    let mut c = Session::default();
    part(&mut c, "Base", [0.0, 0.0, 0.0], "Default");
    part(&mut c, "Arm", [20.0, 0.0, 0.0], "Default");
    ground(&mut c, "Base");
    pin(&mut c, "revolute", "Hinge", "Base", "Arm", [15.0, 5.0, 0.0], [0.0, 0.0, 1.0]);
    limit(&mut c, "Hinge", -90.0, 90.0);
    dynamics(&mut c, "Hinge");
    run(&mut c, "file.save", json!({"path": path}));
}

/// A design with the file at `path` linked as the grounded component "Child".
fn linked(path: &Path) -> (Session, u64) {
    let mut s = Session::default();
    let made = run(&mut s, "component.insert_design", json!({"path": path, "name": "Child"}));
    ground(&mut s, "Child");
    (s, made["component"].as_u64().unwrap())
}

#[test]
fn a_linked_file_that_changed_is_a_stale_link() {
    let dir = temp("stale");
    let path = dir.join("plate.sc");
    save_plate(&path, 10.0, "Default");
    let (mut s, comp) = linked(&path);
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), Vec::<String>::new(), "{r}");
    assert_eq!(r["levels"][0]["links"]["linked_components"], 1, "{r}");

    save_plate(&path, 40.0, "Default");
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), ["stale_link"], "{r}");
    let i = issue(&r, "stale_link");
    assert_eq!(
        (i["severity"].clone(), i["where"]["component"].clone(), i["where"]["level"].clone()),
        (json!("warning"), json!(comp), json!(0)),
        "{r}"
    );
    assert!(i["where"]["file"].as_str().unwrap().ends_with("plate.sc"), "{r}");
    assert_eq!((r["ready"].clone(), r["levels"][0]["links"]["stale"].clone()), (json!(false), json!(1)), "{r}");

    run(&mut s, "component.update_links", json!({}));
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), Vec::<String>::new(), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_joints_a_linked_design_defines_are_hidden_at_this_level() {
    let dir = temp("hidden");
    let path = dir.join("mechanism.sc");
    save_mechanism(&path);
    let (mut s, comp) = linked(&path);
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), ["hidden_child_joints"], "{r}");
    let i = issue(&r, "hidden_child_joints");
    assert_eq!((i["severity"].clone(), i["where"]["component"].clone()), (json!("warning"), json!(comp)), "{r}");
    assert!(i["what"].as_str().unwrap().contains("1 joints (1 of them moving)"), "{r}");
    assert_eq!((r["levels"][0]["links"]["hidden_child_joints"].clone(), r["ready"].clone()), (json!(1), json!(false)), "{r}");
    // This design shows none of them.
    assert!(s.doc.assembly.joints.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_linked_file_that_is_gone_is_unreadable() {
    let dir = temp("gone");
    let path = dir.join("plate.sc");
    save_plate(&path, 10.0, "Default");
    let (mut s, _) = linked(&path);
    std::fs::remove_file(&path).unwrap();
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), ["link_unreadable"], "{r}");
    assert!(issue(&r, "link_unreadable")["what"].as_str().unwrap().contains("missing"), "{r}");
    assert_eq!(r["levels"][0]["links"]["unchecked"], 1, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_copy_with_another_material_than_its_file_has_diverged() {
    let dir = temp("diverged");
    let path = dir.join("plate.sc");
    save_plate(&path, 10.0, "Brass");
    let (mut s, comp) = linked(&path);
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Copper"}));
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), ["diverged_link"], "{r}");
    assert_eq!(issue(&r, "diverged_link")["where"]["component"], comp, "{r}");
    assert_eq!(r["levels"][0]["links"]["diverged"], 1, "{r}");
    // Given the file's own material again, the copy is the file's.
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Brass"}));
    assert_eq!(kinds(&readiness(&mut s), "links"), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A linked subassembly's bodies belong to the components it keeps for its design's (#5526):
/// one of them given another material than the file's has diverged too.
#[test]
fn a_kept_part_with_another_material_than_its_file_has_diverged() {
    let dir = temp("diverged-kept");
    let path = dir.join("pair.sc");
    let mut c = Session::default();
    part(&mut c, "Left", [0.0, 0.0, 0.0], "Brass");
    part(&mut c, "Right", [20.0, 0.0, 0.0], "Brass");
    run(&mut c, "file.save", json!({"path": path}));
    let mut s = Session::default();
    let made = run(&mut s, "component.insert_design", json!({"path": path, "name": "Pair", "structure": true}));
    ground(&mut s, "Pair");
    let comp = made["component"].as_u64().unwrap();
    let left = s.doc.find_component("Left").unwrap();
    assert_eq!(s.doc.link_keeping_component(left), Some(comp), "the part is kept for the design's: {made}");
    assert_eq!(kinds(&readiness(&mut s), "links"), Vec::<String>::new());

    run(&mut s, "material.assign", json!({"bodies": ["LeftBody"], "material": "Copper"}));
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), ["diverged_link"], "{r}");
    let i = issue(&r, "diverged_link");
    assert_eq!(i["where"]["component"], comp, "{r}");
    assert!(i["what"].as_str().unwrap().contains("LeftBody"), "{r}");
    assert_eq!(r["levels"][0]["links"]["diverged"], 1, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A grounded part and an arm on a hinge with neither limits nor dynamics, in the Default material.
fn save_bare_mechanism(path: &Path) {
    let mut c = Session::default();
    part(&mut c, "Base", [0.0, 0.0, 0.0], "Default");
    part(&mut c, "Arm", [20.0, 0.0, 0.0], "Default");
    ground(&mut c, "Base");
    pin(&mut c, "revolute", "Hinge", "Base", "Arm", [15.0, 5.0, 0.0], [0.0, 0.0, 1.0]);
    run(&mut c, "file.save", json!({"path": path}));
}

/// The joints a flexible occurrence of a linked subassembly carries from its design (#5526) are
/// not hidden, and what they lack is given in that design: a hint that says so, not a warning.
/// Made rigid, the occurrence carries none and the design's joint is hidden again.
#[test]
fn the_joints_a_flexible_occurrence_carries_are_not_hidden_and_are_completed_in_their_design() {
    let dir = temp("flexible");
    let path = dir.join("mechanism.sc");
    save_bare_mechanism(&path);
    let mut s = Session::default();
    let made = run(&mut s, "component.insert_design", json!({"path": path, "name": "Child", "flexible": true}));
    ground(&mut s, "Child");
    let comp = made["component"].as_u64().unwrap();
    assert!(s.doc.links[&comp].tree.as_ref().is_some_and(|tree| !tree.flexible.is_empty()), "flexible: {made}");
    let hinge = joint_id(&s, "Hinge");
    assert_ne!(hinge, 0, "the design's hinge is a joint here: {:?}", s.doc.assembly.joints);

    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), Vec::<String>::new(), "{r}");
    assert_eq!(r["levels"][0]["links"]["hidden_child_joints"], 0, "{r}");
    for kind in ["missing_limits", "missing_dynamics"] {
        let i = issue(&r, kind);
        assert_eq!((i["severity"].clone(), i["where"]["joint"].clone()), (json!("hint"), json!(hinge)), "{r}");
        assert!(i["what"].as_str().unwrap().contains("linked subassembly `Child`"), "{r}");
    }

    run(&mut s, "component.link_mode", json!({"component": comp, "flexible": false}));
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), ["hidden_child_joints"], "{r}");
    assert!(issue(&r, "hidden_child_joints")["what"].as_str().unwrap().contains("flexible: true carries them"), "{r}");
    assert!(kinds(&r, "motion").iter().all(|k| k != "missing_dynamics"), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cap_that_is_reached_is_reported() {
    // Occurrences: the mass analysis, which cannot be cut down, is left out and says so.
    let mut s = twin("Default");
    let r = serde_json::to_value(report(&s, &params(), Limits { occurrences: 1, ..LIMITS }).unwrap()).unwrap();
    assert_eq!(
        (r["caps"][0]["kind"].clone(), r["caps"][0]["limit"].clone(), r["caps"][0]["found"].clone()),
        (json!("occurrences"), json!(1), json!(2)),
        "{r}"
    );
    assert!(r["notes"][0].as_str().unwrap().contains("mass reliability was not judged"), "{r}");
    // Parts that were never judged are not ready, and a warning says so.
    assert_eq!(kinds(&r, "mass"), ["analysis_failed"], "{r}");
    assert_eq!(r["ready"], false, "{r}");

    // Issues: the list is cut, the counts are not.
    let s2 = bare_twin("Steel");
    let r = serde_json::to_value(report(&s2, &params(), Limits { issues: 1, ..LIMITS }).unwrap()).unwrap();
    assert_eq!(r["issues"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!((r["counts"]["warnings"].clone(), r["counts"]["hints"].clone()), (json!(1), json!(1)), "{r}");
    assert_eq!((r["caps"][0]["kind"].clone(), r["caps"][0]["found"].clone()), (json!("issues"), json!(2)), "{r}");

    // Motion link hints.
    part(&mut s, "Slide", [40.0, 0.0, 0.0], "Steel");
    pin(&mut s, "slider", "Rail", "Base", "Slide", [45.0, 5.0, 5.0], [1.0, 0.0, 0.0]);
    let r = serde_json::to_value(report(&s, &params(), Limits { hints: 0, ..LIMITS }).unwrap()).unwrap();
    let hints: Vec<&Value> = r["caps"].as_array().unwrap().iter().filter(|c| c["kind"] == "motion_link_hints").collect();
    assert_eq!(hints.len(), 1, "{r}");
    assert_eq!((hints[0]["limit"].clone(), hints[0]["found"].clone()), (json!(0), json!(1)), "{r}");
    assert_eq!(kinds(&r, "motion").iter().filter(|k| *k == "missing_motion_link").count(), 0, "{r}");

    // Linked files: the second is not read, and its component says so.
    let dir = temp("caps");
    let (first, second) = (dir.join("one.sc"), dir.join("two.sc"));
    save_plate(&first, 10.0, "Default");
    save_plate(&second, 20.0, "Default");
    let mut s = Session::default();
    for (name, path) in [("One", &first), ("Two", &second)] {
        run(&mut s, "component.insert_design", json!({"path": path, "name": name}));
        ground(&mut s, name);
    }
    let r = serde_json::to_value(report(&s, &params(), Limits { child_files: 1, ..LIMITS }).unwrap()).unwrap();
    assert_eq!(
        (r["caps"][0]["kind"].clone(), r["caps"][0]["limit"].clone(), r["caps"][0]["found"].clone()),
        (json!("child_files"), json!(1), json!(2)),
        "{r}"
    );
    assert_eq!((r["ready"].clone(), kinds(&r, "links")), (json!(false), vec!["analysis_failed".to_string()]), "{r}");
    assert_eq!((r["levels"][0]["links"]["linked_components"].clone(), r["levels"][0]["links"]["unchecked"].clone()), (json!(2), json!(1)), "{r}");
    let r = readiness(&mut s);
    assert_eq!(r["caps"], json!([]), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rigid_group_underconstraint_flags_every_member_outside_ground() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0], "Steel");
    part(&mut s, "Link", [20.0, 0.0, 0.0], "Steel");
    part(&mut s, "Slider", [40.0, 0.0, 0.0], "Steel");
    ground(&mut s, "Base");
    pin(&mut s, "parallel", "Align", "Base", "Link", [10.0, 5.0, 5.0], [0.0, 0.0, 1.0]);
    pin(&mut s, "rigid", "Weld", "Link", "Slider", [30.0, 5.0, 5.0], [0.0, 0.0, 1.0]);
    let r = readiness(&mut s);
    assert_eq!(r["ready"], false, "{r}");
    assert_eq!(r["levels"][0]["motion"]["unconstrained_occurrences"], 2, "{r}");
    let flagged: Vec<&str> = r["issues"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["kind"] == "underconstrained_occurrence")
        .filter_map(|i| i["what"].as_str())
        .collect();
    assert_eq!(flagged.len(), 2, "{r}");
    assert!(flagged.iter().any(|w| w.contains("Link")) && flagged.iter().any(|w| w.contains("Slider")), "{r}");
}

#[test]
fn motion_link_hints_stop_within_pair_budget_on_many_joints() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0], "Steel");
    part(&mut s, "Arm", [20.0, 0.0, 0.0], "Steel");
    part(&mut s, "Slide", [40.0, 0.0, 0.0], "Steel");
    ground(&mut s, "Base");
    for i in 0..101 {
        pin(&mut s, "revolute", &format!("Hinge{i}"), "Base", "Arm", [15.0, 5.0, 0.0], [0.0, 0.0, 1.0]);
        pin(&mut s, "slider", &format!("Rail{i}"), "Base", "Slide", [35.0, 5.0, 0.0], [1.0, 0.0, 0.0]);
    }
    let r = serde_json::to_value(report(&s, &params(), Limits { issues: 20_000, hints: 20_000, ..LIMITS }).unwrap()).unwrap();
    let hints: Vec<&Value> = r["caps"].as_array().unwrap().iter().filter(|c| c["kind"] == "motion_link_hints").collect();
    assert_eq!(hints.len(), 1, "{r}");
    assert!(hints[0]["detail"].as_str().unwrap().contains("10000"), "{r}");
    assert_eq!(r["levels"][0]["motion"]["motion_link_hints"], 10_000, "{r}");
    assert_eq!(r["issues"].as_array().unwrap().iter().filter(|i| i["kind"] == "missing_motion_link").count(), 10_000, "{r}");
}

#[test]
fn a_copy_of_a_default_material_file_given_another_material_has_diverged() {
    let dir = temp("diverged-default");
    let path = dir.join("plate.sc");
    save_plate(&path, 10.0, "Default");
    let (mut s, comp) = linked(&path);
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Copper"}));
    let r = readiness(&mut s);
    assert_eq!(kinds(&r, "links"), ["diverged_link"], "{r}");
    assert_eq!(issue(&r, "diverged_link")["where"]["component"], comp, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn underconstrained_parent_does_not_flag_unjointed_nested_occurrences() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0], "Steel");
    ground(&mut s, "Base");

    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
    run(&mut s, "component.create", json!({"name": "Child", "parent": "Sub", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "ChildBody"}));
    run(&mut s, "material.assign", json!({"bodies": ["ChildBody"], "material": "Steel"}));
    pin(&mut s, "parallel", "Align", "Base", "Sub", [10.0, 5.0, 5.0], [0.0, 0.0, 1.0]);

    let r = readiness(&mut s);
    let flagged: Vec<&str> = r["issues"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["kind"] == "underconstrained_occurrence")
        .filter_map(|i| i["what"].as_str())
        .collect();
    assert_eq!(flagged.len(), 1, "only top-level Sub should be flagged, not nested Child: {r}");
    assert!(flagged[0].contains("Sub"), "{r}");
    assert_eq!(r["levels"][0]["motion"]["unconstrained_occurrences"], 1, "{r}");
}

#[test]
fn scoped_floating_subassembly_still_reports_unjointed_nested_child_as_floating() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0], "Steel");
    ground(&mut s, "Base");

    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
    run(&mut s, "component.create", json!({"name": "Child", "parent": "Sub", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "ChildBody"}));
    run(&mut s, "material.assign", json!({"bodies": ["ChildBody"], "material": "Steel"}));

    let r = run(&mut s, "inspect.twin_readiness", json!({"component": "Sub"}));
    assert_eq!(r["ready"], false, "{r}");
    assert_eq!(kinds(&r, "motion"), ["floating_group"], "{r}");
    assert_eq!(r["levels"][0]["motion"]["unconstrained_occurrences"], 1, "{r}");
}

/// The one link issue of a report, whose file could not be judged.
fn unread(r: &Value) -> String {
    assert_eq!(kinds(r, "links"), ["link_unreadable"], "{r}");
    assert_eq!((&r["levels"][0]["links"]["unchecked"], &r["levels"][0]["links"]["stale"]), (&json!(1), &json!(0)), "{r}");
    assert_eq!(r["ready"], false, "{r}");
    issue(r, "link_unreadable")["what"].as_str().unwrap().to_string()
}

#[test]
fn a_link_to_a_network_place_or_a_folder_not_allowed_is_not_looked_at() {
    let dir = temp("refused");
    let path = dir.join("plate.sc");
    save_plate(&path, 10.0, "Default");
    let (mut s, comp) = linked(&path);
    let kicad = solidcraft_doc::LinkImporter { format: solidcraft_doc::LinkImporter::KICAD.into(), ..Default::default() };
    let importer = solidcraft_doc::LinkImporter { format: "vendor".into(), plugin: Some("vendor.reader".into()), ..Default::default() };
    // A refused network path: a design, an importer's file and a board are all judged by the text.
    for (file, importer) in [("plate.sc", None), ("plate.vnd", Some(importer.clone())), ("board.kicad_pro", Some(kicad))] {
        let link = s.doc_mut().links.get_mut(&comp).unwrap();
        (link.path, link.importer) = (format!(r"\\server.example\share\{file}"), importer);
        let before = solidcraft_io::vfs::file_calls();
        let what = unread(&readiness(&mut s));
        assert_eq!(solidcraft_io::vfs::file_calls() - before, 0, "{file}: a refused network path is not looked for: {what}");
        assert!(what.contains("not_allowed"), "{file}: {what}");
    }
    // An importer's file outside the design's folder, whose folder is not allowed: it is there,
    // and not read.
    let outside = dir.join("part.vnd");
    std::fs::write(&outside, "not read").unwrap();
    std::fs::create_dir_all(dir.join("designs")).unwrap();
    s.path = Some(dir.join("designs").join("assembly.sc").to_string_lossy().into_owned());
    let link = s.doc_mut().links.get_mut(&comp).unwrap();
    (link.path, link.importer) = (outside.to_string_lossy().into_owned(), Some(importer));
    let r = readiness(&mut s);
    let what = unread(&r);
    assert!(what.contains("not_allowed"), "{what}");
    assert!(r["notes"].as_array().unwrap().iter().any(|n| n.as_str().is_some_and(|n| n.contains("folder that is not allowed"))), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link that names a KiCad project stands for the board beside it, as `component.links` has it.
#[test]
fn a_link_that_names_a_kicad_project_is_judged_by_its_board() {
    let dir = temp("kicad-project");
    let board = |width: u32| {
        let text = format!(r#"(kicad_pcb (general (thickness 2)) (gr_rect (start 0 0) (end {width} 10) (layer "Edge.Cuts")))"#);
        std::fs::write(dir.join("amp.kicad_pcb"), text).unwrap();
    };
    board(20);
    std::fs::write(dir.join("amp.kicad_pro"), "{}").unwrap();
    let mut s = Session::default();
    let made = run(&mut s, "file.insert_gerber", json!({"set": dir.join("amp.kicad_pcb")}));
    run(&mut s, "file.save", json!({"path": dir.join("assembly.sc")}));
    let link = s.doc_mut().links.get_mut(&made["component"].as_u64().unwrap()).unwrap();
    link.path = dir.join("amp.kicad_pro").to_string_lossy().into_owned();
    let stale = |s: &mut Session| {
        let listed = run(s, "component.links", json!({}));
        let r = readiness(s);
        assert_eq!(r["levels"][0]["links"]["unchecked"], 0, "{r}");
        (listed["links"][0]["changed"].clone(), r["levels"][0]["links"]["stale"].clone())
    };
    assert_eq!(stale(&mut s), (json!(false), json!(0)));
    board(25);
    assert_eq!(stale(&mut s), (json!(true), json!(1)));
    let _ = std::fs::remove_dir_all(&dir);
}
