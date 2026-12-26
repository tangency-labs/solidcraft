//! Robot exports that expand linked designs (#24246, docs/urdf.md, docs/mjcf.md, docs/sdf.md):
//! the links, joints, motion links, dynamics and mass overrides of a design a component links
//! come out in the file, each element named behind its placement path, and the reply's report says
//! what was expanded, left out and welded.
//!
//! The fixture is a design that links a design that links a design: `top` holds a hinge and links
//! `mid` as `Arm`; `mid` holds a shoulder joint and links `leaf` as `Tool`; `leaf` holds a hub with
//! two parts on revolute joints, a gear between them, saved limits and dynamics, and a mass override.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::{Mat, joints, mat_mul};
use solidcraft_io::urdf::{LinkedExpansion, Pose, RobotOptions, UrdfJoint, UrdfOptions, UrdfPackage};

use super::super::component_link::robot_links::RobotDesigns;
use super::urdf_tests::{fan, hinge, joint, occ, run, temp, two_cubes};
use crate::Session;

/// The designs of the fixture, as sessions and files.
struct Designs {
    dir: PathBuf,
    leaf: Session,
    mid: Session,
    top: Session,
    mid_path: PathBuf,
}

/// `leaf` saved, `mid` linking it saved, and `top` linking `mid`. Every design has been driven off
/// zero, so a current pose and the reference pose differ: the leaf's J0 at 20 degrees (its gear
/// turns J1 to -10), the mid's Shoulder at 30.
fn designs(tag: &str) -> Designs {
    let dir = temp(tag);
    let mut leaf = fan(&["revolute", "revolute"]);
    run(&mut leaf, "joint.limits", json!({"joint": "J0", "min": -30, "max": 45}));
    run(&mut leaf, "joint.dynamics", json!({"joint": "J0", "effort": 12.5, "velocity": 2.0, "damping": 0.1}));
    run(&mut leaf, "joint.gear", json!({"a": "J0", "b": "J1", "ra": 10, "rb": 20}));
    run(&mut leaf, "component.physical_override", json!({"component": "P0", "mass": 3.0}));
    run(&mut leaf, "joint.drive", json!({"joint": "J0", "value": 20}));
    let leaf_path = dir.join("leaf.sc");
    run(&mut leaf, "file.save", json!({"path": leaf_path}));

    let mut mid = two_cubes();
    joint(&mut mid, "revolute", "Shoulder", json!([[-90, 90]]));
    run(&mut mid, "component.activate", json!({"component": "root"}));
    run(&mut mid, "component.insert_design", json!({"path": leaf_path, "name": "Tool", "translate": [0, 100, 0]}));
    run(&mut mid, "joint.drive", json!({"joint": "Shoulder", "value": 30}));
    let mid_path = dir.join("mid.sc");
    run(&mut mid, "file.save", json!({"path": mid_path}));

    let mut top = hinge();
    run(&mut top, "component.activate", json!({"component": "root"}));
    run(&mut top, "component.insert_design", json!({"path": mid_path, "name": "Arm", "translate": [0, -200, 0]}));
    Designs { dir, leaf, mid, top, mid_path }
}

/// The name of the one placement of `component`.
fn placement(s: &Session, component: &str) -> String {
    let c = s.doc.find_component(component).unwrap_or(0);
    s.doc.occurrence_of(c).map(|o| o.name.clone()).unwrap_or_else(|| panic!("no placement of {component}"))
}

/// What a name becomes in a robot file: every character but `[A-Za-z0-9_]` is `_`.
fn clean(raw: &str) -> String {
    raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// The robot of `s` as the URDF export builds it, expanding linked designs.
fn expanded(s: &Session, mimic: bool) -> UrdfPackage {
    let robot = RobotOptions {
        pose: Pose::Current,
        expand: Some(LinkedExpansion { loader: Arc::new(RobotDesigns { validation: s.validation() }), file: s.path.clone() }),
    };
    let options = UrdfOptions { mimic, robot, ..Default::default() };
    solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &options).unwrap_or_else(|e| panic!("urdf: {e}"))
}

fn link_names(p: &UrdfPackage) -> Vec<&str> {
    p.model.links.iter().map(|l| l.name.as_str()).collect()
}

fn joint_names(p: &UrdfPackage) -> Vec<&str> {
    p.model.joints.iter().map(|j| j.name.as_str()).collect()
}

/// Every name of links and joints is its own: a robot file may not repeat one.
fn assert_unique(p: &UrdfPackage) {
    let mut all: Vec<&str> = [link_names(p), joint_names(p)].concat();
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), n, "{:?} {:?}", link_names(p), joint_names(p));
}

fn close(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9)
}

fn the_joint<'a>(p: &'a UrdfPackage, name: &str) -> &'a UrdfJoint {
    p.model.joints.iter().find(|j| j.name == name).unwrap_or_else(|| panic!("no joint {name}: {:?}", joint_names(p)))
}

/// The entries of `report[key]` whose `field` is `value`.
fn entries<'a>(report: &'a Value, key: &str, field: &str, value: &str) -> Vec<&'a Value> {
    report[key].as_array().map(|a| a.iter().filter(|e| e[field] == value).collect()).unwrap_or_default()
}

/// The welded components of `report` named `component` whose reason says `needle`.
fn welded<'a>(report: &'a Value, component: &str, needle: &str) -> Vec<&'a Value> {
    let said = |e: &&Value| e["reason"].as_str().is_some_and(|r| r.contains(needle));
    entries(report, "welded", "component", component).into_iter().filter(said).collect()
}

/// Every link of the expanded designs, composed at the joint values of the design it is in, sits
/// where that design has its placement, carried by the placement that links it.
fn assert_fk(p: &UrdfPackage, d: &Designs, arm: &str, tool: &str) {
    let scope_of = |name: &str| the_joint(p, name).source.map(|(id, _)| id >> 40).unwrap_or_else(|| panic!("{name} has no value"));
    let (arm_scope, tool_scope) = (scope_of(&format!("{arm}_Shoulder")), scope_of(&format!("{arm}_{tool}_J0")));
    assert!(arm_scope != 0 && tool_scope != 0 && arm_scope != tool_scope, "{arm_scope} {tool_scope}");
    let values = [
        (0, joints::joint_values(&d.top.doc.assembly)),
        (arm_scope, joints::joint_values(&d.mid.doc.assembly)),
        (tool_scope, joints::joint_values(&d.leaf.doc.assembly)),
    ];
    let value = |j: &UrdfJoint| -> f64 {
        j.source
            .and_then(|(id, k)| {
                let (scope, own) = (id >> 40, id & ((1u64 << 40) - 1));
                values.iter().find(|(s, _)| *s == scope)?.1.get(&own)?.get(k).copied()
            })
            .unwrap_or(0.0)
    };
    let frames = p.model.link_frames(value);
    let world = |s: &Session, o: u64| joints::occurrence_world(&s.doc, o);
    let (arm_occ, tool_occ) = (occ(&d.top, "Arm"), occ(&d.mid, "Tool"));
    let (a, b) = (occ(&d.mid, "A"), occ(&d.mid, "B"));
    let (p0, p1) = (occ(&d.leaf, "P0"), occ(&d.leaf, "P1"));
    let at_arm = world(&d.top, arm_occ);
    let at_tool = mat_mul(&at_arm, &world(&d.mid, tool_occ));
    let want = [
        (vec![arm_occ, a], mat_mul(&at_arm, &world(&d.mid, a))),
        (vec![arm_occ, b], mat_mul(&at_arm, &world(&d.mid, b))),
        (vec![arm_occ, tool_occ, p0], mat_mul(&at_tool, &world(&d.leaf, p0))),
        (vec![arm_occ, tool_occ, p1], mat_mul(&at_tool, &world(&d.leaf, p1))),
    ];
    for (path, expected) in want {
        let at = p.model.links.iter().position(|l| l.path == path).unwrap_or_else(|| panic!("no link for {path:?}: {:?}", link_names(p)));
        let got = mat_mul(&frames[at], &p.model.links[at].mesh_origin);
        assert!(close(&got, &expected), "{}: at {got:?}, its design has {expected:?}", p.model.links[at].name);
    }
}

#[test]
fn a_two_level_linked_design_comes_out_as_links_and_joints_named_behind_their_placement_path() {
    let mut d = designs("expand-urdf");
    let (arm, tool) = (placement(&d.top, "Arm"), placement(&d.mid, "Tool"));
    let (arm_c, tool_path) = (clean(&arm), format!("{arm}/{tool}"));
    let tool_c = clean(&tool_path);
    let out = d.dir.join("robot.urdf");
    let r = run(&mut d.top, "file.export_urdf", json!({"path": out, "expand_linked": true, "mimic": true}));
    let xml = std::fs::read_to_string(&out).unwrap_or_else(|e| panic!("{e}"));

    // The shoulder inside the mid design and the two joints of the leaf, each behind the path. J1
    // saved no limits, so it turns without any.
    for (name, own, path, kind, written) in [
        (format!("{arm_c}_Shoulder"), "Shoulder", arm.clone(), "revolute", "revolute"),
        (format!("{tool_c}_J0"), "J0", tool_path.clone(), "revolute", "revolute"),
        (format!("{tool_c}_J1"), "J1", tool_path.clone(), "revolute", "continuous"),
    ] {
        assert!(xml.contains(&format!("<joint name=\"{name}\" type=\"{written}\">")), "{name}: {xml}");
        let found = entries(&r["report"], "expanded", "name", &name);
        assert_eq!(found.len(), 1, "{name}: {r}");
        assert_eq!(found[0]["joint"].as_str(), Some(own), "{r}");
        assert_eq!(found[0]["occurrence_path"].as_str(), Some(path.as_str()), "{r}");
        assert_eq!(found[0]["kind"].as_str(), Some(kind), "{r}");
    }
    assert_eq!(r["report"]["expanded"].as_array().map(Vec::len), Some(3), "{r}");
    // The links the designs hold, and the design's own, unprefixed. The placement's own link is
    // named after its component (`Arm`), not its occurrence (`Arm:1`, which prefixes the child).
    let p = expanded(&d.top, true);
    let names = link_names(&p);
    let wanted =
        ["base_link", "LeafA", "LeafB", "Arm"].map(str::to_string).into_iter().chain(["base_link", "A", "B"].map(|n| format!("{arm_c}_{n}")));
    for name in wanted.chain(["base_link", "Hub", "P0", "P1"].map(|n| format!("{tool_c}_{n}"))) {
        assert!(names.contains(&name.as_str()), "{name}: {names:?}");
    }
    assert_unique(&p);
    assert_eq!(r["links"].as_u64(), Some(p.model.links.len() as u64), "{r}");
    assert_eq!(r["joints"].as_u64(), Some(p.model.joints.len() as u64), "{r}");
    assert_fk(&p, &d, &arm_c, &clean(&tool));
    // The design's own hinge is still the design's, as it was named.
    assert!(joint_names(&p).contains(&"Hinge"), "{:?}", joint_names(&p));
    let _ = std::fs::remove_dir_all(&d.dir);
}

#[test]
fn limits_dynamics_and_overrides_of_the_linked_designs_are_written() {
    let d = designs("expand-values");
    let (arm, tool) = (placement(&d.top, "Arm"), placement(&d.mid, "Tool"));
    let (arm_c, tool_c) = (clean(&arm), clean(&format!("{arm}/{tool}")));
    let p = expanded(&d.top, true);

    // Limits: the shoulder's +-90 degrees, the leaf's J0 from -30 to 45.
    let shoulder = the_joint(&p, &format!("{arm_c}_Shoulder"));
    let (lo, hi) = shoulder.limit.unwrap_or_else(|| panic!("the shoulder has limits"));
    assert!((lo + 90f64.to_radians()).abs() < 1e-12 && (hi - 90f64.to_radians()).abs() < 1e-12, "{lo} {hi}");
    let j0 = the_joint(&p, &format!("{tool_c}_J0"));
    let (lo, hi) = j0.limit.unwrap_or_else(|| panic!("J0 has limits"));
    assert!((lo + 30f64.to_radians()).abs() < 1e-12 && (hi - 45f64.to_radians()).abs() < 1e-12, "{lo} {hi}");
    // Dynamics: what the leaf saved for J0, and nothing for the joint that saved none.
    assert_eq!((j0.dynamics.effort, j0.dynamics.velocity, j0.dynamics.damping), (Some(12.5), Some(2.0), Some(0.1)));
    assert_eq!(the_joint(&p, &format!("{tool_c}_J1")).dynamics.effort, None);
    assert!(p.xml.contains(r#"effort="12.5" velocity="2""#) && p.xml.contains(r#"<dynamics damping="0.1"/>"#), "{}", p.xml);
    // The mass override of a part inside the leaf is the link's mass.
    let p0 = p.model.links.iter().find(|l| l.name == format!("{tool_c}_P0")).and_then(|l| l.inertial);
    assert_eq!(p0.map(|i| i.mass), Some(3.0), "{}", p.xml);
    assert!(p.xml.contains(r#"<mass value="3"/>"#), "{}", p.xml);

    // Left welded, the same design has no such link and not that mass.
    let collapsed =
        solidcraft_io::urdf(&d.top.doc, &d.top.doc.painted(&d.top.model.state()), "t", &UrdfOptions::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(!link_names(&collapsed).contains(&format!("{tool_c}_P0").as_str()), "{:?}", link_names(&collapsed));
    assert!(!collapsed.xml.contains(r#"<mass value="3"/>"#), "{}", collapsed.xml);
    let _ = std::fs::remove_dir_all(&d.dir);
}

#[test]
fn a_motion_link_inside_a_linked_design_is_a_mimic_of_its_own_joints() {
    let mut d = designs("expand-mimic");
    // The hinge of the top design has an id a joint of a linked design has too: ids of designs
    // never meet, so the gear's second wheel still follows its own first.
    let (arm, tool) = (placement(&d.top, "Arm"), placement(&d.mid, "Tool"));
    let tool_c = clean(&format!("{arm}/{tool}"));
    let p = expanded(&d.top, true);
    let follower = the_joint(&p, &format!("{tool_c}_J1"));
    let Some(m) = follower.mimic else { panic!("J1 follows J0: {}", p.xml) };
    assert_eq!(p.model.joints[m.joint].name, format!("{tool_c}_J0"));
    // The gear's second wheel is twice the first: half the turn, the other way.
    assert!((m.multiplier + 0.5).abs() < 1e-12 && m.offset.abs() < 1e-12, "{m:?}");
    assert!(p.xml.contains(&format!("<mimic joint=\"{tool_c}_J0\" multiplier=\"-0.5\" offset=\"0\"/>")), "{}", p.xml);
    // Only the follower has one: the shoulder and the design's hinge are free.
    assert_eq!(p.model.joints.iter().filter(|j| j.mimic.is_some()).count(), 1, "{}", p.xml);
    // Without `mimic` none is written, as before.
    assert!(!expanded(&d.top, false).xml.contains("<mimic"));
    let r = run(&mut d.top, "file.export_urdf", json!({"path": d.dir.join("m.urdf"), "expand_linked": true}));
    assert!(!std::fs::read_to_string(d.dir.join("m.urdf")).unwrap_or_default().contains("<mimic"), "{r}");
    let _ = std::fs::remove_dir_all(&d.dir);
}

#[test]
fn names_are_sanitised_unique_and_the_same_every_time() {
    let mut d = designs("expand-names");
    let arm = clean(&placement(&d.top, "Arm"));
    // A part of the design itself that is named as a part of the linked design will be.
    run(&mut d.top, "component.activate", json!({"component": "root"}));
    run(&mut d.top, "component.create", json!({"name": format!("{arm}_B")}));
    run(&mut d.top, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [300, 0, 0]}));
    let p = expanded(&d.top, false);
    assert_unique(&p);
    let names = link_names(&p);
    assert!(names.contains(&format!("{arm}_B").as_str()) && names.contains(&format!("{arm}_B_2").as_str()), "{names:?}");
    // The design's own part took the plain name, as it always did.
    let own = p.model.links.iter().find(|l| l.path.len() == 1 && l.name == format!("{arm}_B"));
    assert!(own.is_some(), "{names:?}");
    // Nothing a name may not hold: every one is `[A-Za-z0-9_]`.
    for n in names.iter().chain(joint_names(&p).iter()) {
        assert!(n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "{n}");
    }
    // The same export twice names the same elements the same way.
    let again = expanded(&d.top, false);
    assert_eq!((link_names(&p), joint_names(&p), p.xml.as_str()), (link_names(&again), joint_names(&again), again.xml.as_str()));
    let _ = std::fs::remove_dir_all(&d.dir);
}

#[test]
fn the_report_names_what_was_expanded_left_out_and_welded() {
    let mut d = designs("expand-report");
    let arm = placement(&d.top, "Arm");
    let on = run(&mut d.top, "file.export_urdf", json!({"path": d.dir.join("on.urdf"), "expand_linked": true}));
    let report = &on["report"];
    for key in ["expanded", "skipped", "welded"] {
        assert!(report[key].is_array(), "{key}: {on}");
    }
    // Placements no joint reaches are fixed where they are, and say so; none is left welded for
    // a reason of the link.
    assert!(!entries(report, "welded", "occurrence_path", "").is_empty(), "{on}");
    assert!(report["welded"].as_array().unwrap_or(&Vec::new()).iter().all(|w| !w["reason"].as_str().unwrap_or("").contains("expand_linked")), "{on}");
    assert!(!entries(report, "welded", "occurrence_path", &arm).is_empty(), "the tool is fixed inside {arm}: {on}");

    // Not asked to expand: the linked design is one welded block, and the report says why.
    let off = run(&mut d.top, "file.export_urdf", json!({"path": d.dir.join("off.urdf"), "expand_linked": false}));
    assert_eq!(welded(&off["report"], "Arm", "expand_linked is off").len(), 1, "{off}");
    assert_eq!(off["report"]["expanded"], json!([]), "{off}");
    // No option given: the reply is the one an export always had, with no report.
    let plain = run(&mut d.top, "file.export_urdf", json!({"path": d.dir.join("plain.urdf")}));
    assert!(plain.get("report").is_none(), "{plain}");
    let plain = run(&mut d.top, "file.export_mjcf", json!({"path": d.dir.join("plain.xml")}));
    assert!(plain.get("report").is_none(), "{plain}");
    let _ = std::fs::remove_dir_all(&d.dir);
}

/// A, B and a rigid C that closes a loop with them: a joint a robot tree does not hold.
fn loop_of(kind: &str, name: &str) -> Session {
    let mut s = two_cubes();
    joint(&mut s, "revolute", "AB", Value::Null);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "C"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 21]}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": "A", "b": "C", "name": "AC"}));
    run(&mut s, "joint.as_built", json!({"type": kind, "a": "B", "b": "C", "at": {"face": [5, 5, 20]}, "name": name}));
    s
}

#[test]
fn skipped_joints_come_with_their_reasons() {
    let dir = temp("report-skipped");
    let mut s = loop_of("rigid", "BC");
    let urdf = run(&mut s, "file.export_urdf", json!({"path": dir.join("r.urdf"), "expand_linked": false}));
    let skipped = entries(&urdf["report"], "skipped", "joint", "BC");
    assert_eq!(skipped.len(), 1, "{urdf}");
    assert!(skipped[0]["reason"].as_str().is_some_and(|r| r.contains("loop")), "{urdf}");
    assert_eq!(skipped[0]["occurrence_path"], "", "{urdf}");
    // MJCF holds that loop as a weld, so it is no joint left out there; a slider loop it cannot.
    let mjcf = run(&mut s, "file.export_mjcf", json!({"path": dir.join("r.xml"), "expand_linked": false}));
    assert!(entries(&mjcf["report"], "skipped", "joint", "BC").is_empty(), "{mjcf}");
    assert!(mjcf["equalities"].as_u64().unwrap_or(0) >= 1, "{mjcf}");
    let mut s = loop_of("slider", "BC");
    let mjcf = run(&mut s, "file.export_mjcf", json!({"path": dir.join("s.xml"), "expand_linked": false}));
    assert_eq!(entries(&mjcf["report"], "skipped", "joint", "BC").len(), 1, "{mjcf}");
    // A suppressed joint is no joint of the file either.
    let mut s = two_cubes();
    joint(&mut s, "revolute", "Turn", Value::Null);
    run(&mut s, "joint.edit", json!({"joint": "Turn", "suppressed": true}));
    let r = run(&mut s, "file.export_urdf", json!({"path": dir.join("t.urdf"), "expand_linked": false}));
    let found = entries(&r["report"], "skipped", "joint", "Turn");
    assert!(found.len() == 1 && found[0]["reason"].as_str().is_some_and(|r| r.contains("suppressed")), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_design_that_is_gone_stays_one_welded_block_and_says_why() {
    let mut d = designs("expand-missing");
    let at = d.dir.join("robot.urdf");
    run(&mut d.top, "file.export_urdf", json!({"path": at}));
    let before = std::fs::read_to_string(&at).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_file(&d.mid_path).unwrap_or_else(|e| panic!("{e}"));
    let r = run(&mut d.top, "file.export_urdf", json!({"path": at, "expand_linked": true}));
    assert_eq!(welded(&r["report"], "Arm", "not found").len(), 1, "{r}");
    assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("not expanded")))), "{r}");
    assert_eq!(r["report"]["expanded"], json!([]), "{r}");
    // The file is the one the export writes without being asked to expand.
    assert_eq!(std::fs::read_to_string(&at).unwrap_or_default(), before);
    let _ = std::fs::remove_dir_all(&d.dir);
}

#[test]
fn a_design_outside_the_folders_an_agent_may_use_is_not_read() {
    let mut d = designs("expand-scope");
    let out = temp("expand-scope-out");
    let scope = solidcraft_io::vfs::PathScope::new([out.clone()]);
    let r = solidcraft_io::vfs::scoped(Some(scope), || {
        d.top.execute("file.export_urdf", &json!({"path": out.join("r.urdf").to_string_lossy(), "expand_linked": true}))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    // Besides the placement no joint reaches, the linked design is welded for a reason of the folders.
    let refused = |w: &&Value| !w["reason"].as_str().unwrap_or("").contains("no joint");
    assert_eq!(entries(&r["report"], "welded", "component", "Arm").into_iter().filter(refused).count(), 1, "{r}");
    assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("not expanded")))), "{r}");
    assert_eq!(r["report"]["expanded"], json!([]), "{r}");
    let _ = std::fs::remove_dir_all(&d.dir);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn designs_that_link_each_other_are_expanded_once_and_the_link_back_stays_welded() {
    let dir = temp("expand-cycle");
    let (a, b) = (dir.join("a.sc"), dir.join("b.sc"));
    // `a` holds a box; `b` links it; then `a` is saved again linking `b`, so each links the other.
    let mut first = Session::default();
    run(&mut first, "component.create", json!({"name": "Box"}));
    run(&mut first, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut first, "file.save", json!({"path": a}));
    let mut second = Session::default();
    run(&mut second, "component.insert_design", json!({"path": a, "name": "Inner"}));
    run(&mut second, "file.save", json!({"path": b}));
    let mut third = Session::default();
    run(&mut third, "component.insert_design", json!({"path": b, "name": "Inner"}));
    // Write the cyclic container directly so the defensive cycle guard stays covered even after
    // #24121 refuses saving component-link cycles through `file.save`.
    std::fs::write(&a, crate::io::write_design_container(&third.doc).unwrap()).unwrap();
    let mut top = Session::default();
    run(&mut top, "component.insert_design", json!({"path": a, "name": "Loop"}));
    let r = run(&mut top, "file.export_urdf", json!({"path": dir.join("r.urdf"), "expand_linked": true}));
    assert_eq!(welded(&r["report"], "Inner", "links back").len(), 1, "{r}");
    assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("links back")))), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn designs_nested_too_deep_stay_welded() {
    let dir = temp("expand-deep");
    // d0 holds a box, d1 links d0, ... d10 links d9.
    let mut first = Session::default();
    run(&mut first, "component.create", json!({"name": "Box"}));
    run(&mut first, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut first, "file.save", json!({"path": dir.join("d0.sc")}));
    for k in 1..=10 {
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": dir.join(format!("d{}.sc", k - 1)), "name": "Inner"}));
        run(&mut s, "file.save", json!({"path": dir.join(format!("d{k}.sc"))}));
    }
    let mut top = Session::default();
    run(&mut top, "component.insert_design", json!({"path": dir.join("d10.sc"), "name": "Deep"}));
    let r = run(&mut top, "file.export_urdf", json!({"path": dir.join("r.urdf"), "expand_linked": true}));
    assert_eq!(welded(&r["report"], "Inner", "deeper than 8").len(), 1, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `a/robot.<ext>` and `b/robot.<ext>` in `dir`: the same name in two folders, so two exports of
/// one design can be compared as the bytes they are.
fn twin_folders(dir: &std::path::Path) -> (PathBuf, PathBuf) {
    let (a, b) = (dir.join("a"), dir.join("b"));
    for d in [&a, &b] {
        std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("{e}"));
    }
    (a, b)
}

#[test]
fn a_design_without_linked_designs_is_written_as_it_always_was() {
    let mut s = hinge();
    let dir = temp("expand-unchanged");
    let (a, b) = twin_folders(&dir);
    let plain = run(&mut s, "file.export_urdf", json!({"path": a.join("robot.urdf"), "mimic": true}));
    let asked = run(&mut s, "file.export_urdf", json!({"path": b.join("robot.urdf"), "mimic": true, "expand_linked": true, "pose": "reference"}));
    let read = |p: PathBuf| std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert_eq!(read(a.join("robot.urdf")), read(b.join("robot.urdf")), "{plain} {asked}");
    assert_eq!(plain["warnings"], asked["warnings"]);
    assert_eq!(plain["links"], asked["links"]);
    // MJCF too: asking to expand what links nothing, at the pose it is in, changes nothing.
    run(&mut s, "file.export_mjcf", json!({"path": a.join("robot.xml")}));
    run(&mut s, "file.export_mjcf", json!({"path": b.join("robot.xml"), "expand_linked": true, "pose": "current"}));
    assert_eq!(read(a.join("robot.xml")), read(b.join("robot.xml")));
    let direct = solidcraft_io::mjcf(&s.doc, &s.doc.painted(&s.model.state()), "robot").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(String::from_utf8_lossy(&read(a.join("robot.xml"))), direct.xml);
    // And the single link of an SDF model, whatever the new options are left at.
    run(&mut s, "file.export_sdf", json!({"path": a.join("Model")}));
    run(&mut s, "file.export_sdf", json!({"path": b.join("Model"), "kinematics": false, "expand_linked": false}));
    assert_eq!(read(a.join("Model/model.sdf")), read(b.join("Model/model.sdf")));
    let sdf = String::from_utf8_lossy(&read(a.join("Model/model.sdf"))).to_string();
    assert!(sdf.contains("<link name=\"link\">") && !sdf.contains("<joint"), "{sdf}");
    assert!(sdf.contains("<static>true</static>"), "{sdf}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mjcf_expands_linked_designs_with_equality_constraints_and_the_pose_it_is_asked_for() {
    let mut d = designs("expand-mjcf");
    let (arm, tool) = (placement(&d.top, "Arm"), placement(&d.mid, "Tool"));
    let (arm_c, tool_c) = (clean(&arm), clean(&format!("{arm}/{tool}")));
    let (current, reference) = (d.dir.join("current.xml"), d.dir.join("reference.xml"));
    let r = run(&mut d.top, "file.export_mjcf", json!({"path": current, "expand_linked": true}));
    let cur = std::fs::read_to_string(&current).unwrap_or_else(|e| panic!("{e}"));
    for name in [format!("{arm_c}_Shoulder"), format!("{tool_c}_J0"), format!("{tool_c}_J1")] {
        assert!(cur.contains(&format!("<joint name=\"{name}\" type=\"hinge\"")), "{name}: {cur}");
    }
    for body in [format!("{arm_c}_B"), format!("{tool_c}_P0")] {
        assert!(cur.contains(&format!("<body name=\"{body}\"")), "{body}: {cur}");
    }
    // The gear between the leaf's joints is a constraint on those joints, whichever way round.
    assert!(r["equalities"].as_u64().unwrap_or(0) >= 1, "{r}");
    let equality = cur.split("<equality>").nth(1).unwrap_or_default();
    assert!(equality.contains(&format!("{tool_c}_J0")) && equality.contains(&format!("{tool_c}_J1")), "{cur}");
    // The mass the leaf's override gives its part, and the damping its joint saved.
    assert!(cur.contains("mass=\"3\""), "{cur}");
    assert!(cur.contains("damping=\"0.1\""), "{cur}");
    assert_eq!(r["report"]["expanded"].as_array().map(Vec::len), Some(3), "{r}");

    // At the reference pose every joint's `ref` is its zero, and the bodies are not where the
    // design has them now.
    run(&mut d.top, "file.export_mjcf", json!({"path": reference, "expand_linked": true, "pose": "reference"}));
    let refd = std::fs::read_to_string(&reference).unwrap_or_else(|e| panic!("{e}"));
    let find = |xml: &str, start: String| xml.lines().find(|l| l.contains(&start)).map(str::to_string).unwrap_or_default();
    let shoulder = format!("<joint name=\"{arm_c}_Shoulder\" type=\"hinge\"");
    assert!(!find(&cur, shoulder.clone()).contains("ref=\"0\""), "{}", find(&cur, shoulder.clone()));
    assert!(find(&refd, shoulder.clone()).contains("ref=\"0\""), "{}", find(&refd, shoulder));
    let body = format!("<body name=\"{arm_c}_B\"");
    assert_ne!(find(&cur, body.clone()), find(&refd, body));
    let _ = std::fs::remove_dir_all(&d.dir);
}

/// The text of the first `<tag>` of `xml`, as a number.
fn number(xml: &str, tag: &str) -> f64 {
    let text = xml.split(&format!("<{tag}>")).nth(1).and_then(|x| x.split('<').next()).unwrap_or_default();
    text.trim().parse().unwrap_or_else(|e| panic!("<{tag}> {text}: {e}"))
}

/// What a model's `model.sdf` says of joint `name`: from its `<joint` to its `</joint>`.
fn sdf_joint(sdf: &str, name: &str) -> String {
    sdf.split(&format!("<joint name=\"{name}\"")).nth(1).and_then(|x| x.split("</joint>").next()).unwrap_or_default().to_string()
}

#[test]
fn sdf_with_kinematics_has_every_link_and_joint_with_limits_relative_to_the_pose() {
    let mut d = designs("expand-sdf");
    let (arm, tool) = (placement(&d.top, "Arm"), placement(&d.mid, "Tool"));
    let (arm_c, tool_c) = (clean(&arm), clean(&format!("{arm}/{tool}")));
    let model = d.dir.join("Robot");
    let r = run(&mut d.top, "file.export_sdf", json!({"path": model, "expand_linked": true}));
    let sdf = std::fs::read_to_string(model.join("model.sdf")).unwrap_or_else(|e| panic!("{e}"));
    // Links and joints, the expanded designs' among them; moving, so not static.
    assert!(sdf.contains("<static>false</static>"), "{sdf}");
    for name in [format!("{arm_c}_B"), format!("{tool_c}_P0"), format!("{tool_c}_Hub")] {
        assert!(sdf.contains(&format!("<link name=\"{name}\">")), "{name}: {sdf}");
    }
    assert!(sdf.contains(&format!("<joint name=\"{arm_c}_Shoulder\" type=\"revolute\">")), "{sdf}");
    assert!(sdf.contains("<dynamics>") && sdf.contains("<damping>0.1</damping>"), "{sdf}");
    assert!(sdf.contains("<mass>3</mass>"), "{sdf}");
    assert_eq!(sdf.matches("<joint ").count() as u64, r["joints"].as_u64().unwrap_or(u64::MAX), "{r}");
    assert_eq!(sdf.matches("<link ").count() as u64, r["links"].as_u64().unwrap_or(u64::MAX), "{r}");
    assert!(r["joints"].as_u64().unwrap_or(0) >= 3 && r["report"]["expanded"].as_array().map(Vec::len) == Some(3), "{r}");
    // Every mesh a link names is a file of the folder's `meshes/`.
    for line in sdf.lines().filter(|l| l.contains("<uri>")) {
        let file = line.split("<uri>").nth(1).and_then(|x| x.split('<').next()).unwrap_or_default();
        assert!(file.starts_with("meshes/") && model.join(file).is_file(), "{file}");
    }
    // The shoulder's limits are +-90 degrees, written from the pose it is in (30 degrees).
    let shoulder = sdf_joint(&sdf, &format!("{arm_c}_Shoulder"));
    assert!((number(&shoulder, "lower") - (-120f64).to_radians()).abs() < 1e-9, "{shoulder}");
    assert!((number(&shoulder, "upper") - 60f64.to_radians()).abs() < 1e-9, "{shoulder}");
    // At the reference pose the joint is at its zero: the limits are the design's own.
    let model = d.dir.join("Reference");
    run(&mut d.top, "file.export_sdf", json!({"path": model, "expand_linked": true, "pose": "reference"}));
    let sdf = std::fs::read_to_string(model.join("model.sdf")).unwrap_or_else(|e| panic!("{e}"));
    let shoulder = sdf_joint(&sdf, &format!("{arm_c}_Shoulder"));
    assert!((number(&shoulder, "lower") + 90f64.to_radians()).abs() < 1e-9, "{shoulder}");
    assert!((number(&shoulder, "upper") - 90f64.to_radians()).abs() < 1e-9, "{shoulder}");
    let _ = std::fs::remove_dir_all(&d.dir);
}

/// A model that moves is held to the world by a fixed joint on its root link when the design
/// grounds an occurrence (the fixture's `LeafA` is), so that what it grounds does not fall; a
/// static one is the world's own and needs none, and a design with nothing grounded stays free.
#[test]
fn a_moving_sdf_model_is_fixed_to_the_world_and_a_static_one_is_not() {
    let mut d = designs("sdf-world");
    let moving = d.dir.join("Moving");
    let r = run(&mut d.top, "file.export_sdf", json!({"path": moving, "kinematics": true}));
    let sdf = std::fs::read_to_string(moving.join("model.sdf")).unwrap_or_else(|e| panic!("{e}"));
    assert!(sdf.contains("<static>false</static>"), "{sdf}");
    assert!(sdf.contains("<parent>world</parent>"), "{sdf}");
    assert_eq!(sdf.matches("<joint ").count() as u64, r["joints"].as_u64().unwrap_or(u64::MAX), "{r}");
    let still = d.dir.join("Still");
    run(&mut d.top, "file.export_sdf", json!({"path": still, "kinematics": true, "static": true}));
    let sdf = std::fs::read_to_string(still.join("model.sdf")).unwrap_or_else(|e| panic!("{e}"));
    assert!(sdf.contains("<static>true</static>") && !sdf.contains("<parent>world</parent>"), "{sdf}");
    // Nothing grounded (the design's own parts and the placement of `Arm`): moving, but free.
    let grounded: Vec<u64> = d.top.doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).collect();
    assert!(!grounded.is_empty());
    for id in grounded {
        run(&mut d.top, "occurrence.ground", json!({"occurrence": id, "grounded": false}));
    }
    assert!(!d.top.doc.occurrences.iter().any(|o| o.grounded));
    let free = d.dir.join("Free");
    let r = run(&mut d.top, "file.export_sdf", json!({"path": free, "kinematics": true}));
    let sdf = std::fs::read_to_string(free.join("model.sdf")).unwrap_or_else(|e| panic!("{e}"));
    assert!(sdf.contains("<static>false</static>") && !sdf.contains("<parent>world</parent>"), "{sdf}");
    assert_eq!(sdf.matches("<joint ").count() as u64, r["joints"].as_u64().unwrap_or(u64::MAX), "{r}");
    let _ = std::fs::remove_dir_all(&d.dir);
}

#[test]
fn sdf_kinematics_without_expanding_welds_each_linked_design_and_refuses_what_it_cannot_write() {
    let mut d = designs("kinematics-only");
    let model = d.dir.join("Plain");
    let r = run(&mut d.top, "file.export_sdf", json!({"path": model, "kinematics": true}));
    let sdf = std::fs::read_to_string(model.join("model.sdf")).unwrap_or_else(|e| panic!("{e}"));
    // A hinge with or without limits is a `revolute`: Gazebo Sim's DART physics builds a
    // `continuous` joint as a fixed one.
    assert!(sdf.contains("<joint name=\"Hinge\" type=\"revolute\">") && !sdf.contains("type=\"continuous\""), "{sdf}");
    assert!(!sdf.contains("Shoulder"), "{sdf}");
    assert_eq!(welded(&r["report"], "Arm", "expand_linked is off").len(), 1, "{r}");
    // A pose is for a model with joints; a list of bodies for the one link.
    let refused = d.top.execute("file.export_sdf", &json!({"path": d.dir.join("Nope"), "pose": "reference"})).unwrap_err().to_string();
    assert!(refused.contains("pose") && refused.contains("kinematics"), "{refused}");
    let refused =
        d.top.execute("file.export_sdf", &json!({"path": d.dir.join("Nope"), "kinematics": true, "bodies": ["Body1"]})).unwrap_err().to_string();
    assert!(refused.contains("bodies"), "{refused}");
    assert!(!d.dir.join("Nope").exists());
    let _ = std::fs::remove_dir_all(&d.dir);
}

#[test]
fn the_new_keys_are_read_as_the_handlers_read_them() {
    use crate::schema::ParamCheck;
    use crate::schema::file::{ExportMjcfParams, ExportParams, ExportSdfParams, ExportUrdfParams, RobotPose};
    let mut s = hinge();
    let dir = temp("expand-params");
    for cmd in ["file.export_urdf", "file.export_mjcf", "file.export_sdf"] {
        let path = dir.join(format!("{cmd}.out"));
        let e = s.execute(cmd, &json!({"path": path, "pose": "sideways"})).unwrap_err().to_string();
        assert!(e.contains("`pose` must be current or reference"), "{cmd}: {e}");
        let e = s.execute(cmd, &json!({"path": path, "expand_linked": "yes"})).unwrap_err().to_string();
        assert!(e.contains("`expand_linked` must be true or false"), "{cmd}: {e}");
    }
    assert!(s.execute("file.export_sdf", &json!({"path": dir.join("k"), "kinematics": 1})).is_err());
    assert_eq!(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0), 0, "nothing written");
    // The typed contracts take the keys of their own format.
    let urdf = serde_json::from_value::<ExportUrdfParams>(json!({"path": "a.urdf", "expand_linked": true, "pose": "reference"}));
    assert!(urdf.is_ok_and(|p| p.expand_linked == Some(true) && p.pose == Some(RobotPose::Reference)));
    assert!(serde_json::from_value::<ExportMjcfParams>(json!({"path": "a.xml", "pose": "current"})).is_ok());
    assert!(serde_json::from_value::<ExportSdfParams>(json!({"path": "m", "kinematics": true, "expand_linked": false})).is_ok());
    assert!(serde_json::from_value::<ExportMjcfParams>(json!({"path": "a.xml", "pose": "sideways"})).is_err());
    // `file.export` reads them for URDF, MJCF and SDF alone, as it reads every key of one format.
    let read = |p: Value| serde_json::from_value::<ExportParams>(p).map_err(|e| e.to_string());
    let p = read(json!({"path": "a.urdf", "expand_linked": true, "pose": "reference"})).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.expand_linked == Some(true) && p.pose == Some(RobotPose::Reference), "{p:?}");
    let p = read(json!({"path": "a", "format": "mjcf", "pose": "current"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(p.pose, Some(RobotPose::Current));
    let p = read(json!({"path": "a.sdf", "kinematics": true, "expand_linked": true})).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.kinematics == Some(true) && p.expand_linked == Some(true), "{p:?}");
    let p = read(json!({"path": "a.stl", "pose": "sideways", "expand_linked": 3, "kinematics": 4})).unwrap_or_else(|e| panic!("{e}"));
    assert!(p.pose.is_none() && p.expand_linked.is_none() && p.kinematics.is_none(), "{p:?}");
    let e = read(json!({"path": "a.sdf", "pose": "sideways"})).expect_err("a pose the handler refuses");
    assert!(e.contains("`pose` must be current or reference"), "{e}");
    // Under a warning check the keys are known ones.
    s.param_check = ParamCheck::Warn;
    for (cmd, out) in [("file.export_urdf", "w.urdf"), ("file.export_mjcf", "w.xml")] {
        let r = run(&mut s, cmd, json!({"path": dir.join(out), "expand_linked": true, "pose": "reference"}));
        assert!(r.get("param_warnings").is_none(), "{cmd}: {r}");
    }
    let r = run(&mut s, "file.export_sdf", json!({"path": dir.join("W"), "kinematics": true, "pose": "reference"}));
    assert!(r.get("param_warnings").is_none() && r["links"].as_u64().unwrap_or(0) >= 2, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replies_match_their_output_schemas() {
    use crate::schema::file::{MjcfExportResult, SdfExportResult, UrdfExportResult};
    use crate::schema::output_schema_for;
    use crate::schema::tests::conforms;
    let mut s = hinge();
    let dir = temp("expand-schemas");
    let urdf = run(&mut s, "file.export_urdf", json!({"path": dir.join("a.urdf"), "expand_linked": true}));
    let mjcf = run(&mut s, "file.export_mjcf", json!({"path": dir.join("a.xml")}));
    let one = run(&mut s, "file.export_sdf", json!({"path": dir.join("One")}));
    let many = run(&mut s, "file.export_sdf", json!({"path": dir.join("Many"), "kinematics": true}));
    let schema = output_schema_for::<UrdfExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &urdf), "{urdf}");
    let schema = output_schema_for::<MjcfExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &mjcf), "{mjcf}");
    let schema = output_schema_for::<SdfExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &one) && conforms(schema.as_value(), schema.as_value(), &many), "{one} {many}");
    // One link has no count of its own and no report; the model with its kinematics has both.
    assert!(one.get("links").is_none() && one.get("report").is_none(), "{one}");
    assert!(many["links"].as_u64().unwrap_or(0) >= 3 && many["joints"].as_u64().unwrap_or(0) >= 2 && many["report"].is_object(), "{many}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #24613: `file.export` with `model_threads` adds `modelled_threads` to a URDF, MJCF, SDF or
/// exporter plugin's reply as to the others, so each of their output schemas declares it (the schemas accept undeclared
/// keys, so a reply's conforming alone would not show it), and a reply that carries it conforms.
#[test]
fn robot_export_replies_declare_the_modelled_thread_count() {
    use crate::schema::file::{MjcfExportResult, SdfExportResult, UrdfExportResult};
    use crate::schema::output_schema_for;
    use crate::schema::tests::conforms;
    for (name, schema, reply) in [
        (
            "URDF",
            output_schema_for::<UrdfExportResult>(),
            json!({"path": "a.urdf", "format": "Urdf", "files": ["a.urdf"], "links": 2, "joints": 1, "warnings": [], "modelled_threads": 1}),
        ),
        (
            "MJCF",
            output_schema_for::<MjcfExportResult>(),
            json!({"path": "a.xml", "format": "Mjcf", "files": ["a.xml"], "bodies": 2, "joints": 1, "equalities": 0, "warnings": [], "modelled_threads": 1}),
        ),
        (
            "SDF",
            output_schema_for::<SdfExportResult>(),
            json!({"path": "M", "format": "Sdf", "name": "M", "files": ["M/model.sdf"], "bodies": 2, "decals": 0, "warnings": [], "modelled_threads": 1}),
        ),
        (
            "plugin",
            output_schema_for::<crate::schema::plugin::ExportedFile>(),
            json!({"path": "a.smp", "files": ["a.smp"], "bytes": 10, "format": "smp.json", "plugin": "Sample", "modelled_threads": 1}),
        ),
    ] {
        let declared = schema.as_value()["properties"].get("modelled_threads").is_some();
        assert!(declared, "{name}'s reply declares modelled_threads: {}", schema.as_value());
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{name}: {reply}");
    }
}

/// #30145 review: `model_threads` exports a scratch copy of the design, which has no file of its
/// own. The linked designs are read only from the folders beside the design's file, so the copy
/// takes the design's file as its host: a saved design that links others writes the same URDF,
/// with the same expanded joints, with `model_threads` as without it. Before, the copy had no host
/// file and the expansion did not find the linked designs.
#[test]
fn model_threads_keeps_the_expansion_of_linked_designs() {
    let mut d = designs("expand-model-threads");
    run(&mut d.top, "file.save", json!({"path": d.dir.join("top.sc")}));
    let (a, b) = twin_folders(&d.dir);
    let plain = run(&mut d.top, "file.export", json!({"path": a.join("robot.urdf"), "expand_linked": true, "mimic": true}));
    let threaded =
        run(&mut d.top, "file.export", json!({"path": b.join("robot.urdf"), "expand_linked": true, "mimic": true, "model_threads": "all"}));
    assert_eq!(threaded["modelled_threads"], json!(0), "{threaded}");
    assert_eq!(plain["report"]["expanded"].as_array().map(Vec::len), Some(3), "{plain}");
    assert_eq!(plain["report"], threaded["report"], "the same joints expanded");
    let read = |p: PathBuf| std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert_eq!(read(a.join("robot.urdf")), read(b.join("robot.urdf")), "the same file");
    let _ = std::fs::remove_dir_all(&d.dir);
}

/// A link that keeps its design's components (a linked subassembly, #5526) has them in this design
/// already: expanding linked designs takes them as they are, and does not read the design again.
#[test]
fn a_link_that_keeps_its_components_is_not_expanded_again() {
    let d = designs("kept");
    let mut top = hinge();
    run(&mut top, "component.activate", json!({"component": "root"}));
    run(&mut top, "component.insert_design", json!({"path": d.mid_path, "name": "Arm", "translate": [0, -200, 0], "structure": true}));
    let p = expanded(&top, false);
    assert!(p.warnings.iter().any(|w| w.contains("`Arm` keeps its components here as a linked subassembly")), "{:?}", p.warnings);
    assert!(!p.report.expanded.iter().any(|e| e.joint == "Shoulder"), "{:?}", p.report.expanded);
    assert!(!joint_names(&p).iter().any(|n| n.ends_with("_Shoulder")), "{:?}", joint_names(&p));
    // Placed with no joint, it is fixed where it is, but never welded as a linked design.
    assert!(!p.report.welded.iter().any(|w| w.component == "Arm" && !w.reason.contains("fixed")), "{:?}", p.report.welded);
    assert_unique(&p);
    let _ = std::fs::remove_dir_all(&d.dir);
}

/// The same link with its occurrence flexible (#5526): the design's Shoulder is a joint of this
/// design already, between the occurrence's own copies of A and B. It is written once, as a
/// moving joint between their links, as this design holds it, and never again from the file.
#[test]
fn a_flexible_link_that_keeps_its_components_has_its_joints_once() {
    let d = designs("kept-flexible");
    let mut top = hinge();
    run(&mut top, "component.activate", json!({"component": "root"}));
    run(
        &mut top,
        "component.insert_design",
        json!({"path": d.mid_path, "name": "Arm", "translate": [0, -200, 0], "structure": true, "flexible": true}),
    );
    let here: Vec<&str> = top.doc.assembly.joints.iter().map(|j| j.name.as_str()).filter(|n| n.contains("Shoulder")).collect();
    assert_eq!(here, ["Shoulder"], "the flexible occurrence has the design's Shoulder");
    let p = expanded(&top, false);
    assert!(p.warnings.iter().any(|w| w.contains("`Arm` keeps its components here as a linked subassembly")), "{:?}", p.warnings);
    assert!(!p.report.expanded.iter().any(|e| e.joint.contains("Shoulder")), "{:?}", p.report.expanded);
    assert!(!p.report.skipped.iter().any(|s| s.joint.contains("Shoulder")), "{:?}", p.report.skipped);
    let shoulders: Vec<&str> = joint_names(&p).into_iter().filter(|n| n.contains("Shoulder")).collect();
    assert_eq!(shoulders, ["Shoulder"], "{:?}", joint_names(&p));
    // A moving joint with the design's limits, between the links of the copies of A and B.
    assert!(p.xml.contains("<joint name=\"Shoulder\" type=\"revolute\">"), "{}", p.xml);
    let shoulder = the_joint(&p, "Shoulder");
    assert!(shoulder.limit.is_some() && shoulder.source.is_some(), "{shoulder:?}");
    let mut ends: Vec<&str> = [shoulder.parent, shoulder.child].iter().filter_map(|&i| p.model.links.get(i)).map(|l| l.name.as_str()).collect();
    ends.sort_unstable();
    assert_eq!(ends, ["A", "B"], "{:?}", link_names(&p));
    assert!(!p.report.welded.iter().any(|w| w.component == "Arm" && !w.reason.contains("fixed")), "{:?}", p.report.welded);
    assert_unique(&p);
    let _ = std::fs::remove_dir_all(&d.dir);
}
