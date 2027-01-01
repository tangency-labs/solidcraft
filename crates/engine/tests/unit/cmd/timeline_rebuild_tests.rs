//! The stepped shaft of #37828, ⌀12 to 10 mm and ⌀8 to 18 mm with a ⌀4 bore through it: its volume
//! is π(36−4)·10 + π(16−4)·8 = 416π mm³, and with the ⌀8 land at ⌀10 π(36−4)·10 + π(25−4)·8 = 488π.
//!
//! The plate of #37754, 40 × 24 × 10 mm with one upright edge rounded to R and a bore of ⌀d at
//! (12, 12): its volume is 10·(40·h − (1 − π/4)·R² − π·d²/4) mm³, h being its height.

use std::f64::consts::{PI, TAU};
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

pub(super) fn run(s: &mut Session, id: &str, p: Value) -> Value {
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
pub(super) fn as_step(s: &mut Session, dir: &Path) -> Session {
    let path = dir.join("part.step");
    run(s, "file.export_step", json!({"path": path.to_str().unwrap()}));
    let mut read = Session::default();
    run(&mut read, "file.insert_step", json!({"path": path.to_str().unwrap()}));
    read
}

pub(super) fn volume(s: &mut Session) -> f64 {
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

pub(super) fn rebuild(s: &mut Session, dir: &Path, p: Value) -> (Value, Session) {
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
    for (bytes, eight) in [(stl(8, 0), true), (stl(96, 24), false)] {
        let mut s = from_stl(dir.path(), bytes);
        let kinds = json!({"kinds": ["turned", "straight"]});
        let plan = run(&mut s, "inspect.propose_timeline", kinds.clone());
        assert!(plan["ready"] == false && plan["why"].is_string(), "{plan}");
        let check = run(&mut s, "inspect.check_timeline", kinds);
        assert!(check["status"] == "not_checked" && check["why"].is_string(), "{check}");
        let path = dir.path().join("never.solidcraft");
        let params = json!({"path": path.to_str().unwrap(), "kinds": ["turned", "straight"]});
        assert!(s.execute("import.rebuild_timeline", &params).is_err());
        assert!(!path.exists());
        // As features, eight flat sides are eight flat sides.
        let plan = run(&mut s, "inspect.propose_timeline", json!({}));
        let round = |d: &Value| d["kind"] == "diameter" || d["kind"] == "bore";
        assert!(eight == (plan["ready"] == true && !plan["dimensions"].as_array().unwrap().iter().any(round)), "{plan}");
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
        let plan = run(&mut s, "inspect.propose_timeline", json!({"kinds": ["turned"]}));
        let whys: Vec<&str> = plan["unresolved"].as_array().unwrap().iter().map(|u| u["why"].as_str().unwrap()).collect();
        assert!(plan["ready"] == false && whys.contains(&why) && whys.contains(&"interrupted"), "{name}: {plan}");
        assert_eq!(run(&mut s, "inspect.check_timeline", json!({"kinds": ["turned"]}))["status"], "not_checked", "{name}");
        let path = dir.path().join("never.solidcraft");
        let refused = s.execute("import.rebuild_timeline", &json!({"path": path.to_str().unwrap(), "kinds": ["turned"]})).unwrap_err().to_string();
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
    assert!(s.execute("inspect.propose_timeline", &json!({"drive": ["total_length"]})).is_err(), "all of a turned part's drive");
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

/// The plate, its bore as deep as `deep`.
fn plate(s: &mut Session, deep: f64) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 24, "height": 10, "operation": "new"}));
    run(s, "solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 3}));
    run(s, "solid.cylinder", json!({"base": [12, 12, 10], "axis": [0, 0, -1], "radius": 3, "height": deep, "operation": "cut"}));
}

fn plate_volume(height: f64, r: f64, d: f64) -> f64 {
    10.0 * (40.0 * height - (1.0 - PI / 4.0) * r * r - PI * d * d / 4.0)
}

/// The design saved as STL and read into a new one.
pub(super) fn as_mesh(s: &mut Session, dir: &Path) -> Session {
    let path = dir.join("plate.stl");
    run(s, "file.export_stl", json!({"path": path.to_str().unwrap()}));
    from_stl(dir, std::fs::read(&path).unwrap())
}

/// The design's one body turned 30° about x and moved, as an assembly places it.
fn at_an_angle(s: &mut Session) {
    let cos = 0.75_f64.sqrt();
    let body = s.world_state().unwrap().bodies[0].name.clone();
    run(s, "component.from_bodies", json!({"bodies": [body]}));
    let occurrence = s.doc.occurrences.last().unwrap().id;
    let matrix = [[1.0, 0.0, 0.0, 5.0], [0.0, cos, -0.5, 7.0], [0.0, 0.5, cos, -3.0], [0.0, 0.0, 0.0, 1.0]];
    run(s, "occurrence.move", json!({"occurrence": occurrence, "matrix": matrix, "capture": true, "move_grounded": true}));
}

/// Each dimension's id, measured value and whether it drives.
fn plate_dimensions(plan: &Value) -> Vec<(String, f64, bool)> {
    let one = |d: &Value| (d["id"].as_str().unwrap().to_owned(), d["measured"].as_f64().unwrap(), d["drives"].as_bool().unwrap());
    plan["dimensions"].as_array().unwrap().iter().map(one).collect()
}

const PLATE: [(&str, f64, bool); 9] = [
    ("width", 40.0, true),
    ("width_straight", 37.0, false),
    ("height", 24.0, true),
    ("height_straight", 21.0, false),
    ("depth", 10.0, true),
    ("corner_1", 3.0, true),
    ("hole_1", 6.0, true),
    ("hole_1_x", 12.0, true),
    ("hole_1_y", 12.0, true),
];

fn has_the_plates_dimensions(plan: &Value, tol: f64) {
    let found = plate_dimensions(plan);
    assert_eq!(found.len(), PLATE.len(), "{plan}");
    for ((id, measured, drives), (want_id, want, want_drives)) in found.iter().zip(PLATE) {
        assert!(id == want_id && (measured - want).abs() <= tol && *drives == want_drives, "{id} {measured} {drives}, not {want_id} {want}");
    }
    for d in plan["dimensions"].as_array().unwrap().iter().filter(|d| d["drives"] == true) {
        let want = PLATE.iter().find(|w| d["id"] == w.0).unwrap().1;
        assert!((d["value"].as_f64().unwrap() - want).abs() < 1e-12, "the measured value beside the nominal one: {d}");
    }
}

pub(super) fn change(s: &mut Session, name: &str, to: &str) {
    run(s, "parameters.change", json!({"changes": {name: to}}));
}

/// R3 to R5, then ⌀6 to ⌀8, with the envelope held; then saved, opened and edited again.
fn the_envelope_holds(s: &mut Session, dir: &Path) {
    let near = |s: &mut Session, want: f64| {
        let v = volume(s);
        assert!((v - want).abs() < 1e-3, "{v}, not {want}");
    };
    near(s, plate_volume(24.0, 3.0, 6.0));
    change(s, "corner_1", "5 mm");
    near(s, plate_volume(24.0, 5.0, 6.0));
    change(s, "hole_1", "8 mm");
    near(s, plate_volume(24.0, 5.0, 8.0));
    let after = run(s, "inspect.propose_timeline", json!({"kinds": ["straight"]}));
    let want = [40.0, 35.0, 24.0, 19.0, 10.0, 5.0, 8.0, 12.0, 12.0];
    for ((id, measured, _), want) in plate_dimensions(&after).iter().zip(want) {
        assert!((measured - want).abs() < 1e-6, "{id} is {measured}, not {want}");
    }
    let path = dir.join("edited.solidcraft");
    run(s, "file.save_as", json!({"path": path.to_str().unwrap(), "overwrite": true}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": path.to_str().unwrap()}));
    change(&mut again, "corner_1", "3 mm");
    near(&mut again, plate_volume(24.0, 3.0, 8.0));
}

/// The example's numbers, against the formula above worked out by hand.
#[test]
fn the_plates_volumes_are_those_of_the_issue() {
    for ((h, r, d), want) in [((24.0, 3.0, 6.0), 9297.942), ((24.0, 5.0, 6.0), 9263.606), ((24.0, 5.0, 8.0), 9043.695), ((26.0, 5.0, 6.0), 10063.606)]
    {
        assert!((plate_volume(h, r, d) - want).abs() < 1e-3);
    }
}

#[test]
fn a_plate_from_a_mesh_is_rebuilt_as_a_sketch_and_an_extrude() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    plate(&mut made, 10.0);
    let mut s = as_mesh(&mut made, dir.path());
    let before = s.revision;
    let plan = run(&mut s, "inspect.propose_timeline", json!({}));
    assert!(plan["ready"] == true && plan["kind"] == "straight" && plan["source"] == "mesh", "{plan}");
    has_the_plates_dimensions(&plan, 0.05);
    let loops: Vec<usize> = plan["profile"].as_array().unwrap().iter().map(|l| l.as_array().unwrap().len()).collect();
    assert_eq!(loops.len(), 2, "the outline and the bore: {plan}");
    // Both ends, and every cut between them: 24 evenly over 10 mm.
    let mesh = &plan["mesh"];
    assert!(mesh["enough"] == true && mesh["lands"].as_array().unwrap().len() == 2, "{mesh}");
    let cuts = mesh["cuts"].as_array().unwrap();
    assert_eq!(cuts.len(), 24);
    for (i, cut) in cuts.iter().enumerate() {
        let at = 10.0 * (i as f64 + 0.5) / 24.0;
        assert!((cut["at_mm"].as_f64().unwrap() - at).abs() < 1e-3, "{cut}");
        assert!(cut["max_off_mm"].as_f64().unwrap() < 0.05 && (cut["covered"].as_f64().unwrap() - 1.0).abs() < 0.01, "{cut}");
    }
    let check = run(&mut s, "inspect.check_timeline", json!({}));
    assert!(check["status"] == "matches" && check["differs"] == json!([]), "{check}");
    // Where it is off most, how much, and over how many points that was looked for.
    assert!(check["max_mm"].as_f64().unwrap() <= check["allowed_mm"].as_f64().unwrap() && check["max_at"].as_array().unwrap().len() == 3, "{check}");
    assert!(check["sampled_points"].as_u64().unwrap() > 1000, "{check}");
    assert_eq!(s.revision, before, "neither changes the design");
    let (reply, mut opened) = rebuild(&mut s, dir.path(), json!({}));
    assert_eq!(reply["parameters"], json!(["width", "height", "depth", "corner_1", "hole_1", "hole_1_x", "hole_1_y"]));
    assert_eq!(s.revision, before);
    assert_eq!(opened.doc.features.len(), 2);
    let sketch = opened.doc.features[0].id;
    let sketch = run(&mut opened, "sketch.inspect", json!({"sketch": sketch}));
    assert_eq!(sketch["dof"], 0, "fully constrained: {sketch}");
    the_envelope_holds(&mut opened, dir.path());
}

/// The same after the mesh or the exact body has been placed at an angle: its own x and y stay
/// those of the sketch.
#[test]
fn a_plate_at_an_angle_keeps_its_own_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    plate(&mut made, 10.0);
    for (tol, mut s) in [(0.05, as_mesh(&mut made, dir.path())), (1e-6, as_step(&mut made, dir.path()))] {
        at_an_angle(&mut s);
        let plan = run(&mut s, "inspect.propose_timeline", json!({}));
        has_the_plates_dimensions(&plan, tol);
        let (reply, mut opened) = rebuild(&mut s, dir.path(), json!({"overwrite": true}));
        assert_eq!(reply["check"]["status"], "matches", "{reply}");
        the_envelope_holds(&mut opened, dir.path());
        // A blind bore there is still named.
    }
    let mut blind = Session::default();
    plate(&mut blind, 7.0);
    let mut s = as_mesh(&mut blind, dir.path());
    at_an_angle(&mut s);
    assert_eq!(run(&mut s, "inspect.propose_timeline", json!({"kinds": ["straight"]}))["ready"], false);
}

/// What drives is chosen: with the straight side held at 21 mm, R3 to R5 makes the plate 26 mm
/// high; with the height held at 24 mm it leaves 19 mm of the side.
#[test]
fn the_straight_side_or_the_whole_height_drives() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    plate(&mut made, 10.0);
    let mut s = as_mesh(&mut made, dir.path());
    let trials = json!([{"set": {"corner_1": 5}, "keep": ["height", "height_straight", "hole_1_x"]}]);
    let after = |check: &Value, id: &str| {
        let d = check["trials"][0]["dimensions"].as_array().unwrap().iter().find(|d| d["id"] == id).cloned().unwrap();
        (d["before"].as_f64().unwrap(), d["after"].as_f64().unwrap())
    };
    let near = |(a, b): (f64, f64), (c, d): (f64, f64)| (a - c).abs() < 1e-6 && (b - d).abs() < 1e-6;
    let held = run(&mut s, "inspect.check_timeline", json!({"trials": trials}));
    assert!(held["trials"][0]["why"].is_null(), "{held}");
    assert!(near(after(&held, "height"), (24.0, 24.0)) && near(after(&held, "height_straight"), (21.0, 19.0)), "{held}");
    assert_eq!(held["trials"][0]["broken"], json!(["height_straight"]));
    // Only the round lies elsewhere: the walls beside it end elsewhere.
    let moved = |check: &Value| -> Vec<String> {
        check["trials"][0]["moved"].as_array().unwrap().iter().map(|m| m["dimension"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(moved(&held), ["corner_1"]);

    let straight = json!({"drive": ["height_straight"], "trials": trials});
    let grown = run(&mut s, "inspect.check_timeline", straight);
    assert!(near(after(&grown, "height"), (24.0, 26.0)) && near(after(&grown, "height_straight"), (21.0, 21.0)), "{grown}");
    assert!(near(after(&grown, "hole_1_x"), (12.0, 12.0)) && near(after(&grown, "hole_1_y"), (12.0, 12.0)), "{grown}");
    assert_eq!(grown["trials"][0]["broken"], json!(["height"]));
    assert_eq!(moved(&grown), ["corner_1", "height"]);
    let instead =
        |check: &Value, id: &str| check["proposal"]["dimensions"].as_array().unwrap().iter().find(|d| d["id"] == id).unwrap()["instead"].clone();
    assert_eq!((instead(&held, "height"), instead(&grown, "height")), (json!("height_straight"), json!("height_straight")));

    let (_, mut opened) = rebuild(&mut s, dir.path(), json!({"drive": ["height_straight"]}));
    change(&mut opened, "corner_1", "5 mm");
    let v = volume(&mut opened);
    assert!((v - plate_volume(26.0, 5.0, 6.0)).abs() < 1e-3, "{v}");
    // One that follows takes no value, and three of one chain cannot all drive.
    for refused in [
        json!({"values": {"height_straight": 20}}),
        json!({"keep": ["width_straight"]}),
        json!({"drive": ["nothing"]}),
        json!({"drive": ["height", "corner_1", "height_straight"]}),
        json!({"drive": ["height_straight"], "values": {"height": 25}}),
    ] {
        assert!(s.execute("inspect.propose_timeline", &refused).is_err(), "{refused}");
    }
    for refused in [json!([{"set": {"height_straight": 20}}]), json!([{"set": {"corner_1": -1}}]), json!([{"set": {}, "keep": ["none"]}])] {
        assert!(s.execute("inspect.check_timeline", &json!({"trials": refused})).is_err(), "{refused}");
    }
    let too_round = run(&mut s, "inspect.check_timeline", json!({"trials": [{"set": {"corner_1": 30}}]}));
    assert!(too_round["trials"][0]["why"].is_string(), "{too_round}");
}

/// A bore that ends 3 mm short is not made a through one: its floor and its wall are named, and
/// nothing is made.
#[test]
fn a_blind_bore_never_goes_through() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    plate(&mut made, 7.0);
    for mut s in [as_mesh(&mut made, dir.path()), as_step(&mut made, dir.path())] {
        let before = s.revision;
        let plan = run(&mut s, "inspect.propose_timeline", json!({"kinds": ["straight"]}));
        assert!(plan["ready"] == false && plan["kind"] == "straight", "{plan}");
        let mut whys: Vec<&str> = plan["unresolved"].as_array().unwrap().iter().map(|u| u["why"].as_str().unwrap()).collect();
        whys.sort_unstable();
        assert_eq!(whys, ["floor", "short"], "{plan}");
        assert!(plan["why"].as_str().unwrap().contains("mesh.section_stack"), "{plan}");
        assert_eq!(run(&mut s, "inspect.check_timeline", json!({"kinds": ["straight"]}))["status"], "not_checked");
        for p in [
            json!({"kinds": ["straight"], "path": dir.path().join("never.solidcraft").to_str().unwrap()}),
            json!({"kinds": ["straight"], "here": true}),
        ] {
            assert!(s.execute("import.rebuild_timeline", &p).is_err());
        }
        assert!(s.revision == before && !dir.path().join("never.solidcraft").exists());
    }
}

/// Beside the body in the same design: one Undo takes it all away, and nothing of it is left where
/// the result does not match.
#[test]
fn rebuilt_beside_the_reference_and_undone_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    plate(&mut made, 10.0);
    let mut s = as_mesh(&mut made, dir.path());
    at_an_angle(&mut s);
    run(&mut s, "parameters.add", json!({"name": "depth", "expression": "4 mm"}));
    let (bodies, before) = (s.world_state().unwrap().bodies.len(), s.doc.clone());
    assert!(s.execute("import.rebuild_timeline", &json!({"here": true, "values": {"corner_1": 5}})).is_err(), "it differs");
    assert!(s.execute("import.rebuild_timeline", &json!({"here": true, "path": "x.solidcraft"})).is_err());
    assert_eq!(s.doc, before, "refused: nothing is left behind");
    let active = s.active_component;
    let reply = run(&mut s, "import.rebuild_timeline", json!({"here": true}));
    assert_eq!(s.active_component, active);
    assert!(reply["component"].is_u64() && reply["parameters"].as_array().unwrap().contains(&json!("depth_2")), "{reply}");
    let state = s.world_state().unwrap();
    assert_eq!((state.bodies.len(), s.doc.features.len()), (bodies + 1, before.features.len() + 2));
    // It lies on the reference, and is edited where it stands.
    let name = reply["body"].as_str().unwrap().to_owned();
    let of = |s: &mut Session| run(s, "inspect.measure", json!({"body": name}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((of(&mut s) - plate_volume(24.0, 3.0, 6.0)).abs() < 1e-3);
    change(&mut s, "corner_1", "5 mm");
    assert!((of(&mut s) - plate_volume(24.0, 5.0, 6.0)).abs() < 1e-3);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((s.world_state().unwrap().bodies.len(), &s.doc), (bodies, &before));
}

/// The names a design has are no names for the new parameters, whatever has them, nor are those the
/// rebuild itself uses; and a component that is edited stays the active one, made or not.
#[test]
fn a_rebuild_beside_the_body_keeps_to_names_and_component() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    plate(&mut made, 10.0);
    let mut s = as_mesh(&mut made, dir.path());
    run(&mut s, "parameters.add", json!({"name": "depth", "expression": "deep", "unit": "text"}));
    let own = run(&mut s, "component.create", json!({"name": "Own", "activate": true}))["component"].as_u64().unwrap();
    assert_eq!(s.active_component, own);
    let reply = run(&mut s, "import.rebuild_timeline", json!({"here": true}));
    assert!(reply["parameters"].as_array().unwrap().contains(&json!("depth_2")), "{reply}");
    assert_eq!(s.active_component, own);
    let failed = super::here::in_new_component(&mut s, "Never", |s| {
        assert_ne!(s.active_component, own);
        s.execute("solid.extrude", &json!({"sketch": "none", "distance": 1}))
    });
    assert!(failed.is_err() && s.active_component == own);
}

/// Walls 10 apart and 14 high under a round 1 higher: r = (5² + 1²) / 2 = 13 about (5, 2). With its
/// centre at x = 6 the top is still on the part. At x = 11 it is beside it, and the part is only
/// 2 + √(13² - 1²) = 14.961481 high.
#[test]
fn an_edit_the_whole_height_does_not_survive_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    run(&mut made, "sketch.create", json!({"name": "S", "plane": "xy"}));
    run(&mut made, "sketch.line", json!({"points": [[0, 14], [0, 0], [10, 0], [10, 14]], "ids": ["a", "b", "c"]}));
    run(&mut made, "sketch.arc.center_point", json!({"center": [5, 2], "start": "c.end", "end": "a.start"}));
    run(&mut made, "sketch.finish", json!({}));
    run(&mut made, "solid.extrude", json!({"sketch": "S", "distance": 6, "operation": "new"}));
    let mut s = as_step(&mut made, dir.path());
    let check = run(&mut s, "inspect.check_timeline", json!({"trials": [{"set": {"corner_1_x": 11}}, {"set": {"corner_1_x": 6}}]}));
    assert_eq!(check["status"], "matches", "{check}");
    let why = check["trials"][0]["why"].as_str().unwrap_or_default();
    assert!(why.contains("`height` at 15 mm") && why.contains("14.961481 mm"), "{}", check["trials"]);
    assert!(check["trials"][1]["why"].is_null(), "the top is still on the part: {}", check["trials"]);
}

/// Other profiles: a slot, a bracket with a notch and two holes, and a wedge no wall of which but
/// one is square to another.
#[test]
fn other_straight_parts_are_rebuilt_too() {
    let dir = tempfile::tempdir().unwrap();
    let extruded = |draw: &dyn Fn(&mut Session)| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "xy"}));
        draw(&mut s);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 6, "operation": "new"}));
        s
    };
    let slot = extruded(&|s| {
        run(s, "sketch.line", json!({"points": [[5, 0], [25, 0]], "ids": ["a"]}));
        run(s, "sketch.line", json!({"points": [[25, 10], [5, 10]], "ids": ["b"]}));
        run(s, "sketch.arc.center_point", json!({"center": [25, 5], "start": "a.end", "end": "b.start"}));
        run(s, "sketch.arc.center_point", json!({"center": [5, 5], "start": "b.end", "end": "a.start"}));
    });
    let bracket = extruded(&|s| {
        let points = json!([[0, 0], [30, 0], [30, 12], [20, 12], [20, 8], [10, 8], [10, 12], [0, 12]]);
        run(s, "sketch.line", json!({"points": points, "closed": true}));
        run(s, "sketch.circle.center", json!({"center": [5, 5], "radius": 2}));
        run(s, "sketch.circle.center", json!({"center": [25, 5], "radius": 3}));
    });
    let wedge = extruded(&|s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [30, 0], [12, 20]], "closed": true}));
    });
    let round = 25.0 * PI;
    for (name, mut made, want, drives) in
        [("slot", slot, 6.0 * (200.0 + round), 3), ("bracket", bracket, 6.0 * (360.0 - 40.0 - 13.0 * PI), 12), ("wedge", wedge, 6.0 * 300.0, 4)]
    {
        let mut s = as_step(&mut made, dir.path());
        let (reply, mut opened) = rebuild(&mut s, dir.path(), json!({"overwrite": true}));
        assert_eq!(reply["check"]["proposal"]["kind"], "straight", "{name}: {reply}");
        assert_eq!(reply["parameters"].as_array().unwrap().len(), drives, "{name}: {reply}");
        let sketch = opened.doc.features[0].id;
        assert_eq!(run(&mut opened, "sketch.inspect", json!({"sketch": sketch}))["dof"], 0, "{name}");
        assert!((volume(&mut opened) - want).abs() < 1e-3, "{name}: {}, not {want}", volume(&mut opened));
    }
}

/// An edit is tried on a turned part as well.
#[test]
fn a_shafts_edit_is_tried_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut made = Session::default();
    shaft(&mut made);
    let mut s = as_step(&mut made, dir.path());
    let check = run(&mut s, "inspect.check_timeline", json!({"trials": [{"set": {"diameter_2": 10}, "keep": ["diameter_1"]}]}));
    let tried = &check["trials"][0];
    let after: Vec<f64> = tried["dimensions"].as_array().unwrap().iter().map(|d| d["after"].as_f64().unwrap()).collect();
    let want = [12.0, 10.0, 4.0, 10.0, 18.0];
    assert!(after.len() == want.len() && after.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{tried}");
    assert!(
        tried["moved"].as_array().unwrap().len() == 1 && tried["moved"][0]["dimension"] == "diameter_2" && tried["broken"] == json!([]),
        "{tried}"
    );
}
