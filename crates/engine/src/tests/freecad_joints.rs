//! A FreeCAD assembly's joints come in with its parts (#30003): `jointed.FCStd` (made by
//! `make_jointed_fcstd.py` beside it) grounds a base and ties an arm to it with a revolute joint,
//! a carriage with a slider, a linked pin with a cylindrical joint and a knob with a fixed one.
//! Every expected number is from that script: the arm turned 30° on the base's top face, the
//! carriage 25 mm in front of it, the pin 12 mm off its side and spun 20°.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::joints::{Joint, JointKind};

use super::run;
use crate::*;

const JOINTED_FCSTD: &[u8] = include_bytes!("../../../io/src/native_cad/fixtures/jointed.FCStd");

/// `jointed.FCStd` in a fresh temp directory.
fn file(tag: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-freecad-joints-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("jointed.FCStd");
    std::fs::write(&path, JOINTED_FCSTD).unwrap();
    (dir, path.to_string_lossy().to_string())
}

/// Every body's box in the world, in µm, sorted.
fn boxes(s: &Session) -> Vec<[i64; 6]> {
    let mut out: Vec<[i64; 6]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let bb = solidcraft_kernel::measure(&b.body).unwrap().bbox;
            um([bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z])
        })
        .collect();
    out.sort();
    out
}

fn um(b: [f64; 6]) -> [i64; 6] {
    b.map(|v| (v * 1e3).round() as i64)
}

/// The boxes FreeCAD has: the base, the knob on it, the pin's cylinder where it is modelled, the
/// carriage `gap` mm in front of the base, the pin `out` mm off its side, and the arm.
fn file_boxes(arm: [f64; 6], gap: f64, out: f64) -> Vec<[i64; 6]> {
    let mut want = vec![
        um([0.0, 0.0, 0.0, 100.0, 60.0, 10.0]),
        um([45.0, 25.0, 10.0, 55.0, 35.0, 20.0]),
        um([-4.0, -4.0, 0.0, 4.0, 4.0, 30.0]),
        um([35.0, -gap - 12.0, 0.0, 65.0, -gap, 10.0]),
        um([100.0 + out, 26.0, 1.0, 130.0 + out, 34.0, 9.0]),
        um(arm),
    ];
    want.sort();
    want
}

/// The arm's box as the file has it: 80 × 20, turned 30° about z, the centre (40, 10) of its
/// bottom face on (50, 30).
fn arm_as_saved() -> [f64; 6] {
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    let (x, y) = (50.0 - (40.0 * cos - 10.0 * sin), 30.0 - (40.0 * sin + 10.0 * cos));
    [x - 20.0 * sin, y, 10.0, x + 80.0 * cos, y + 80.0 * sin + 20.0 * cos, 20.0]
}

fn joint<'a>(s: &'a Session, name: &str) -> &'a Joint {
    s.doc.assembly.joints.iter().find(|j| j.name == name).unwrap_or_else(|| panic!("no joint {name}"))
}

/// The name of the component occurrence `occ` places.
fn part(s: &Session, occ: u64) -> String {
    let component = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().component;
    s.doc.components.iter().find(|c| c.id == component).unwrap().name.clone()
}

fn warnings(r: &Value) -> Vec<String> {
    r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// Either reader: the three joints FreeCAD's file has between parts come in with its values and
/// its two-ended limits, the fixed joint and the one-ended limit are named, the joined parts
/// leave the rigid group, and every body is where FreeCAD has it.
#[test]
fn a_freecad_assemblys_joints_come_in_and_no_part_moves() {
    for reader in ["solidcraft", "cadmpeg"] {
        let (dir, path) = file(reader);
        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", json!({"path": path, "history": "solids", "reader": reader}));
        assert_eq!(r["joints_added"].as_array().map(Vec::len), Some(3), "{reader}: {r}");
        assert_eq!(s.doc.assembly.joints.len(), 3, "{reader}");

        let hinge = joint(&s, "Hinge");
        assert_eq!(hinge.kind, JointKind::Revolute, "{reader}");
        assert_eq!((part(&s, hinge.a.occurrence), part(&s, hinge.b.occurrence)), ("Arm".to_string(), "Base".to_string()), "{reader}");
        assert!(close(hinge.values[0], (-30f64).to_radians()), "{reader}: {:?}", hinge.values);
        let (lo, hi) = hinge.limits[0].unwrap();
        assert!(close(lo, (-45f64).to_radians()) && close(hi, 60f64.to_radians()), "{reader}: {lo} {hi}");

        let rail = joint(&s, "Rail");
        assert_eq!(rail.kind, JointKind::Slider, "{reader}");
        assert_eq!((part(&s, rail.a.occurrence), part(&s, rail.b.occurrence)), ("Base".to_string(), "Carriage".to_string()), "{reader}");
        assert!(close(rail.values[0], -25.0), "{reader}: {:?}", rail.values);
        let (lo, hi) = rail.limits[0].unwrap();
        assert!(close(lo, -40.0) && close(hi, -10.0), "{reader}: {lo} {hi}");

        let sleeve = joint(&s, "Sleeve");
        assert_eq!(sleeve.kind, JointKind::Cylindrical, "{reader}");
        assert_eq!(part(&s, sleeve.a.occurrence), "Base", "{reader}");
        assert!(close(sleeve.values[0], (-160f64).to_radians()) && close(sleeve.values[1], 12.0), "{reader}: {:?}", sleeve.values);
        assert_eq!(sleeve.limits, vec![None, None], "{reader}");

        let said = warnings(&r);
        assert!(said.iter().any(|w| w.contains("Weld") && w.contains("fixed joints are not imported yet")), "{reader}: {said:?}");
        assert!(said.iter().any(|w| w.contains("Sleeve") && w.contains("only the maximum of its distance")), "{reader}: {said:?}");
        assert!(!said.iter().any(|w| w.contains("moved") || w.contains("does not hold")), "{reader}: {said:?}");

        // The joined parts move on their joints; the grounded base and the rest stay held.
        for j in [hinge, rail, sleeve] {
            for occ in [j.a.occurrence, j.b.occurrence] {
                assert_eq!(s.doc.rigid_group_holding(occ).is_some(), part(&s, occ) == "Base", "{reader}: {}", part(&s, occ));
            }
        }
        // Below the import's own occurrence, which is grounded as the design's first part.
        let top = r["occurrence"].as_u64().unwrap();
        for o in s.doc.occurrences.iter().filter(|o| o.id != top) {
            assert_eq!(o.grounded, part(&s, o.id) == "Base", "{reader}: {}", o.name);
        }
        let group = s.doc.rigid_group_of(r["component"].as_u64().unwrap()).unwrap();
        assert_eq!(r["rigid_members"].as_u64(), Some(s.doc.rigid_group_members(group).len() as u64), "{reader}: {r}");

        assert_eq!(boxes(&s), file_boxes(arm_as_saved(), 25.0, 12.0), "{reader}");
        let sol = crate::cmd::joints::resolve(&mut s);
        assert!(sol.conflicts.is_empty() && sol.errors.is_empty(), "{reader}: {:?} {:?}", sol.conflicts, sol.errors);
        assert_eq!(boxes(&s), file_boxes(arm_as_saved(), 25.0, 12.0), "{reader}: after a solve");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A joint's value reads as it does in FreeCAD, and driving it moves its own part alone: the arm
/// at 0° lies along the base, the carriage stops at the limit the file gives, and the pin moves
/// out along its axis.
#[test]
fn an_imported_joint_moves_its_part_as_the_file_limits_it() {
    let (dir, path) = file("drive");
    let mut s = Session::default();
    // As a plain insert reads it: a file with joints is not rebuilt from its history, so its
    // solids come in, and the joints with them.
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(r["joints_added"].as_array().map(Vec::len), Some(3), "{r}");

    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 0}));
    let along = [10.0, 20.0, 10.0, 90.0, 40.0, 20.0];
    assert_eq!(boxes(&s), file_boxes(along, 25.0, 12.0));

    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -10}));
    assert_eq!(boxes(&s), file_boxes(along, 10.0, 12.0));
    // Past the file's maximum of -10 mm: it stays there.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    assert_eq!(boxes(&s), file_boxes(along, 10.0, 12.0));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -40}));
    assert_eq!(boxes(&s), file_boxes(along, 40.0, 12.0));

    run(&mut s, "joint.drive", json!({"joint": "Sleeve", "values": [-160, 30]}));
    assert_eq!(boxes(&s), file_boxes(along, 40.0, 30.0));
    let _ = std::fs::remove_dir_all(dir);
}

/// Flattened, the file's solids are bodies of one component: there is no part to join.
#[test]
fn a_flattened_freecad_assembly_gets_no_joints() {
    let (dir, path) = file("flat");
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "history": "solids", "flatten": true}));
    assert!(r.get("joints_added").is_none(), "{r}");
    assert!(s.doc.assembly.joints.is_empty());
    assert_eq!(boxes(&s), file_boxes(arm_as_saved(), 25.0, 12.0));
    let _ = std::fs::remove_dir_all(dir);
}

/// Opening the file makes the joints too, and they are saved with the design.
#[test]
fn opening_a_freecad_assembly_makes_its_joints() {
    let (dir, path) = file("open");
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path, "history": "solids"}));
    assert_eq!(r["joints_added"].as_array().map(Vec::len), Some(3), "{r}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let names: Vec<&str> = reopened.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["Hinge", "Rail", "Sleeve"]);
    let _ = std::fs::remove_dir_all(dir);
}
