//! The stepped shaft of #37828, ⌀12 to 10 mm and ⌀8 to 18 mm with a ⌀4 bore through it: its volume
//! is π(36−4)·10 + π(16−4)·8 = 416π mm³, and with the ⌀8 land at ⌀10 π(36−4)·10 + π(25−4)·8 = 488π.

use std::f64::consts::{PI, TAU};
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn shaft(s: &mut Session) {
    run(s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 6, "height": 10, "operation": "new"}));
    run(s, "solid.cylinder", json!({"base": [0, 0, 10], "axis": [0, 0, 1], "radius": 4, "height": 8, "operation": "join"}));
    run(s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 2, "height": 18, "operation": "cut"}));
}

/// The design saved as STEP and read into a new one.
fn as_step(s: &mut Session, dir: &Path) -> Session {
    let path = dir.join("part.step");
    run(s, "file.export_step", json!({"path": path.to_str().unwrap()}));
    let mut read = Session::default();
    run(&mut read, "file.insert_step", json!({"path": path.to_str().unwrap()}));
    read
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// Each dimension's id, measured value and value.
fn dimensions(plan: &Value) -> Vec<(String, f64, f64)> {
    let one = |d: &Value| (d["id"].as_str().unwrap().to_owned(), d["measured"].as_f64().unwrap(), d["value"].as_f64().unwrap());
    plan["dimensions"].as_array().unwrap().iter().map(one).collect()
}

const WANT: [(&str, f64); 5] = [("diameter_1", 12.0), ("diameter_2", 8.0), ("bore_1", 4.0), ("shoulder_1", 10.0), ("total_length", 18.0)];

/// The shaft's five dimensions, measured within `tol` and proposed as the round values.
fn has_the_shafts_dimensions(plan: &Value, tol: f64) {
    let found = dimensions(plan);
    assert_eq!(found.len(), WANT.len(), "{plan}");
    for ((id, measured, value), (want_id, want)) in found.iter().zip(WANT) {
        assert!(id == want_id && (measured - want).abs() <= tol && (value - want).abs() < 1e-12, "{id} {measured} {value}, not {want_id} {want}");
    }
}

fn rebuild(s: &mut Session, dir: &Path, p: Value) -> (Value, Session) {
    let path: PathBuf = dir.join("rebuilt.solidcraft");
    let mut p = p;
    p["path"] = Value::from(path.to_str().unwrap());
    let reply = run(s, "import.rebuild_timeline", p);
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path.to_str().unwrap()}));
    (reply, opened)
}

/// The ⌀8 land at ⌀10 and nothing else: the other lands, the shoulder and the length stay, through
/// Undo and Redo.
fn only_the_journal_changes(s: &mut Session) {
    assert!((volume(s) - 416.0 * PI).abs() < 1e-3, "{}", volume(s));
    run(s, "parameters.change", json!({"changes": {"diameter_2": "10 mm"}}));
    assert!((volume(s) - 488.0 * PI).abs() < 1e-3, "{}", volume(s));
    let again = run(s, "inspect.propose_timeline", json!({}));
    let want = [12.0, 10.0, 4.0, 10.0, 18.0];
    for ((id, measured, _), want) in dimensions(&again).iter().zip(want) {
        assert!((measured - want).abs() < 1e-6, "{id} is {measured}, not {want}");
    }
    run(s, "edit.undo", json!({}));
    assert!((volume(s) - 416.0 * PI).abs() < 1e-3);
    run(s, "edit.redo", json!({}));
    assert!((volume(s) - 488.0 * PI).abs() < 1e-3);
}

#[test]
fn a_stepped_shaft_from_step_is_rebuilt_as_a_sketch_and_a_revolve() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    shaft(&mut made);
    let mut s = as_step(&mut made, dir.path());
    let before = s.revision;
    let plan = run(&mut s, "inspect.propose_timeline", json!({"kinds": ["turned"]}));
    assert!(plan["ready"] == true && plan["source"] == "exact" && plan["unresolved"] == json!([]), "{plan}");
    assert!((plan["axis"]["share"].as_f64().unwrap() - 1.0).abs() < 1e-9, "every face is evidence: {plan}");
    let mut ends: Vec<f64> = plan["axis"]["ends"].as_array().unwrap().iter().map(|p| p[2].as_f64().unwrap()).collect();
    ends.sort_by(f64::total_cmp);
    assert!(ends[0].abs() < 1e-6 && (ends[1] - 18.0).abs() < 1e-6, "{plan}");
    has_the_shafts_dimensions(&plan, 1e-6);
    let check = run(&mut s, "inspect.check_timeline", json!({}));
    assert!(check["status"] == "matches" && check["differs"] == json!([]), "{check}");
    assert_eq!(check["faces_checked"], plan["axis"]["faces"].as_array().unwrap().len());
    assert_eq!(s.revision, before, "neither changes the design");

    let (reply, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    assert_eq!(reply["parameters"], json!(["diameter_1", "diameter_2", "bore_1", "shoulder_1", "total_length"]));
    // The import stays as it was; the new design has nothing but the sketch and the Revolve.
    assert_eq!(s.revision, before);
    let kinds: Vec<String> = opened.doc.features.iter().map(|f| f.kind.type_name().to_owned()).collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    let sketch = opened.doc.features[0].id;
    let sketch = run(&mut opened, "sketch.inspect", json!({"sketch": sketch}));
    assert_eq!(sketch["dof"], 0, "fully constrained: {sketch}");
    only_the_journal_changes(&mut opened);
}

#[test]
fn a_rotated_occurrence_is_rebuilt_where_it_stands() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    shaft(&mut made);
    let mut s = as_step(&mut made, dir.path());
    // Turned 30° about x and moved: the axis is (0, −sin 30°, cos 30°) through (5, 7, −3).
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    let body = s.world_state().unwrap().bodies[0].name.clone();
    run(&mut s, "component.from_bodies", json!({"bodies": [body]}));
    let occurrence = s.doc.occurrences.last().unwrap().id;
    let matrix = [[1.0, 0.0, 0.0, 5.0], [0.0, cos, -sin, 7.0], [0.0, sin, cos, -3.0], [0.0, 0.0, 0.0, 1.0]];
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "matrix": matrix, "capture": true, "move_grounded": true}));
    let plan = run(&mut s, "inspect.propose_timeline", json!({}));
    has_the_shafts_dimensions(&plan, 1e-6);
    let dir_found: Vec<f64> = plan["axis"]["dir"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(dir_found.iter().zip([0.0, -sin, cos]).all(|(a, b)| (a - b).abs() < 1e-9), "{dir_found:?}");
    let (reply, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    assert_eq!(reply["check"]["status"], "matches", "{reply}");
    only_the_journal_changes(&mut opened);
}

/// The shaft as a binary STL of `n` flat sides, those from `from` on.
fn stl(n: u32, from: u32) -> Vec<u8> {
    let outline = [[2.0, 0.0], [6.0, 0.0], [6.0, 10.0], [4.0, 10.0], [4.0, 18.0], [2.0, 18.0]];
    let at = |i: u32, k: usize| {
        let a = TAU * f64::from(i % n) / f64::from(n);
        let [r, z] = outline[k % 6];
        [r * cad_geom::det::cos(a), r * cad_geom::det::sin(a), z]
    };
    let mut triangles = Vec::new();
    for i in from..n {
        for k in 0..6 {
            triangles.extend([[at(i, k), at(i + 1, k), at(i + 1, k + 1)], [at(i, k), at(i + 1, k + 1), at(i, k + 1)]]);
        }
    }
    if from > 0 {
        // The two flat ends of the sector left out: the section as two rectangles, seen from there.
        for (i, turned) in [(from, false), (0, true)] {
            for [a, b, c, d] in [[0, 1, 2, 3], [0, 3, 4, 5]] {
                for [p, q, r] in [[a, b, c], [a, c, d]] {
                    triangles.push(if turned { [at(i, p), at(i, r), at(i, q)] } else { [at(i, p), at(i, q), at(i, r)] });
                }
            }
        }
    }
    let mut out = vec![0_u8; 80];
    out.extend(u32::try_from(triangles.len()).unwrap().to_le_bytes());
    for t in triangles {
        out.extend([0_u8; 12]);
        for v in t.iter().flatten() {
            out.extend((*v as f32).to_le_bytes());
        }
        out.extend([0_u8; 2]);
    }
    out
}

fn from_stl(dir: &Path, bytes: Vec<u8>) -> Session {
    let path = dir.join("part.stl");
    std::fs::write(&path, bytes).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": path.to_str().unwrap()}));
    s
}

#[test]
fn a_stepped_shaft_from_a_mesh_is_rebuilt_with_what_its_triangles_show() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = from_stl(dir.path(), stl(96, 0));
    let plan = run(&mut s, "inspect.propose_timeline", json!({}));
    assert!(plan["ready"] == true && plan["source"] == "mesh", "{plan}");
    has_the_shafts_dimensions(&plan, 0.05);
    let mesh = &plan["mesh"];
    assert_eq!((mesh["triangle_count"].as_u64(), mesh["enough"].as_bool()), (Some(96 * 12), Some(true)));
    for land in mesh["lands"].as_array().unwrap() {
        assert!(land["directions"] == 96 && (land["largest_gap_deg"].as_f64().unwrap() - 3.75).abs() < 1e-3, "{land}");
    }
    // A facet's middle lies r(1 − cos 1.875°) inside, 0.0032 mm at ⌀12.
    for cut in mesh["cuts"].as_array().unwrap() {
        assert!(cut["max_off_mm"].as_f64().unwrap() < 0.05 && (cut["covered"].as_f64().unwrap() - 1.0).abs() < 0.01, "{cut}");
    }
    let (reply, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    assert_eq!(reply["check"]["status"], "matches", "{reply}");
    only_the_journal_changes(&mut opened);
}

/// Eight sides, and a round with a quarter left out: neither is said to be round, and nothing is
/// made of it.
#[test]
fn a_mesh_with_too_little_of_the_round_is_not_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    for bytes in [stl(8, 0), stl(96, 24)] {
        let mut s = from_stl(dir.path(), bytes);
        let plan = run(&mut s, "inspect.propose_timeline", json!({}));
        assert!(plan["ready"] == false && plan["why"].is_string(), "{plan}");
        let check = run(&mut s, "inspect.check_timeline", json!({}));
        assert!(check["status"] == "not_checked" && check["why"].is_string(), "{check}");
        let path = dir.path().join("never.solidcraft");
        assert!(s.execute("import.rebuild_timeline", &json!({"path": path.to_str().unwrap()})).is_err());
        assert!(!path.exists());
    }
}

/// A keyway, a hole beside the axis and a missing sector are each named, with why, and never
/// filled: the check is not made and no design comes of it.
#[test]
fn what_is_not_turned_is_named_and_not_filled() {
    let cuts = [
        ("keyway", json!({"corner": [3, -1, 11], "length": 3, "width": 2, "height": 5, "operation": "cut"}), "oblique"),
        ("sector", json!({"corner": [0, 0, -1], "length": 10, "width": 10, "height": 30, "operation": "cut"}), "oblique"),
    ];
    let dir = tempfile::tempdir().unwrap();
    let mut parts: Vec<(&str, Session, &str)> = Vec::new();
    for (name, cut, why) in cuts {
        let mut made = Session::default();
        shaft(&mut made);
        run(&mut made, "solid.box", cut);
        parts.push((name, as_step(&mut made, dir.path()), why));
    }
    let mut made = Session::default();
    shaft(&mut made);
    run(&mut made, "solid.cylinder", json!({"base": [5, 0, 0], "axis": [0, 0, 1], "radius": 0.5, "height": 10, "operation": "cut"}));
    parts.push(("hole", as_step(&mut made, dir.path()), "off_axis"));
    for (name, mut s, why) in parts {
        let plan = run(&mut s, "inspect.propose_timeline", json!({}));
        let whys: Vec<&str> = plan["unresolved"].as_array().unwrap().iter().map(|u| u["why"].as_str().unwrap()).collect();
        assert!(plan["ready"] == false && whys.contains(&why) && whys.contains(&"interrupted"), "{name}: {plan}");
        assert_eq!(run(&mut s, "inspect.check_timeline", json!({}))["status"], "not_checked", "{name}");
        let path = dir.path().join("never.solidcraft");
        let refused = s.execute("import.rebuild_timeline", &json!({"path": path.to_str().unwrap()})).unwrap_err().to_string();
        assert!(refused.contains("not explained") && !path.exists(), "{name}: {refused}");
    }
}

/// A value away from the body's differs and says where; a kept one takes no other, and an axis may
/// be given or picked by its faces.
#[test]
fn values_keeps_and_axes_are_the_callers() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    shaft(&mut made);
    let mut s = as_step(&mut made, dir.path());
    let check = run(&mut s, "inspect.check_timeline", json!({"values": {"diameter_2": 10}}));
    assert!(check["status"] == "differs" && check["differs"].to_string().contains("diameter_2"), "{check}");
    // 5 in place of 4 mm for the radius: the surfaces are 1 mm apart.
    assert!((check["max_mm"].as_f64().unwrap() - 1.0).abs() < 0.01, "{check}");
    let kept = run(&mut s, "inspect.propose_timeline", json!({"keep": ["bore_1", "total_length", "shoulder_1"]}));
    let is_kept = |d: &Value| d["kept"] == true && d["value"] == d["measured"];
    assert_eq!(kept["dimensions"].as_array().unwrap().iter().filter(|d| is_kept(d)).count(), 3, "{kept}");
    for refused in [
        json!({"keep": ["bore_1"], "values": {"bore_1": 5}}),
        json!({"keep": ["bore_9"]}),
        json!({"values": {"bore_1": -1}}),
        json!({"tolerance": 0}),
        json!({"kinds": []}),
        json!({"body": "Missing"}),
        json!({"axis": "Missing"}),
        json!({"axis": {"origin": [0, 0, 0], "dir": [0, 0, 0]}}),
    ] {
        assert!(s.execute("inspect.propose_timeline", &refused).is_err(), "{refused}");
    }
    for given in [
        json!({"axis": "Z"}),
        json!({"axis": {"origin": [0, 0, 5], "dir": [0, 0, 2]}}),
        json!({"axis": {"face": [4, 0, 14]}}),
        json!({"faces": [[0, 6, 5], [0, 4, 14]]}),
    ] {
        has_the_shafts_dimensions(&run(&mut s, "inspect.propose_timeline", given), 1e-6);
    }
    let other = run(&mut s, "inspect.propose_timeline", json!({"axis": "X"}));
    assert!(other["ready"] == false && other["unresolved"].as_array().is_some_and(|u| !u.is_empty()), "{other}");
    let none = run(&mut s, "inspect.propose_timeline", json!({"faces": [[100, 0, 0]]}));
    assert!(none["ready"] == false && none["axis"].is_null() && none["axes"].as_array().unwrap().len() == 1, "{none}");
    assert!(s.execute("import.rebuild_timeline", &json!({})).unwrap_err().to_string().contains("path"));
}

/// The new design is written only where its caller may write, and over a file only when asked.
#[test]
fn the_new_design_keeps_to_the_callers_folders() {
    use solidcraft_io::vfs::{PathScope, scoped};
    let (dir, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = Session::default();
    shaft(&mut s);
    let p = json!({"path": elsewhere.path().join("made.solidcraft").to_str().unwrap()});
    let refused = scoped(Some(PathScope::new([dir.path().to_path_buf()])), || s.execute("import.rebuild_timeline", &p));
    assert!(refused.is_err() && !elsewhere.path().join("made.solidcraft").exists());
    run(&mut s, "import.rebuild_timeline", p.clone());
    assert!(s.execute("import.rebuild_timeline", &p).is_err(), "it is not replaced unasked");
    let mut over = p;
    over["overwrite"] = Value::Bool(true);
    run(&mut s, "import.rebuild_timeline", over);
}

/// A file put at the path while the body is being rebuilt stays, unless it may be replaced.
#[test]
fn a_file_made_meanwhile_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    shaft(&mut s);
    let (mut made, _) = super::rebuilt(&mut s, &json!({})).unwrap();
    for name in ["part.solidcraft", "part.json"] {
        let path = dir.path().join(name);
        let text = path.to_str().unwrap();
        std::fs::write(&path, "another's").unwrap();
        assert!(super::save(&mut made, text, false).is_err(), "{name}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "another's", "{name}");
        super::save(&mut made, text, true).unwrap();
        std::fs::remove_file(&path).unwrap();
        super::save(&mut made, text, false).unwrap();
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": text}));
        assert!((volume(&mut opened) - 416.0 * PI).abs() < 1e-3, "{name}");
    }
    let gone = dir.path().join("gone/part.solidcraft");
    assert!(super::save(&mut made, gone.to_str().unwrap(), false).unwrap_err().to_string().contains("no longer exists"));
}

/// A plugin that only listens may ask both questions; making the design is an edit.
#[test]
fn the_two_questions_only_read() {
    let effect = |id: &str| crate::find_command(id).unwrap().effect;
    for id in ["inspect.propose_timeline", "inspect.check_timeline"] {
        assert_eq!(effect(id), craft_plugin::Effect::Read, "{id}");
    }
    assert_eq!(effect("import.rebuild_timeline"), craft_plugin::Effect::Edit);
}
