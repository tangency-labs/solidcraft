use std::f64::consts::PI;
use std::path::{Path, PathBuf};

use cad_geom::det::DetMath;
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn err(s: &mut Session, id: &str, p: Value) -> String {
    match s.execute(id, &p) {
        Ok(v) => panic!("{id} {p} should fail, gave {v}"),
        Err(e) => e.to_string(),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

/// A measured volume against an analytic one: the measure is within 0.1% of a cylinder's volume,
/// while the changes these tests make move it by 5% or more.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs()
}

fn row(s: &mut Session, name: &str) -> Value {
    let l = run(s, "parameters.list", json!({}));
    l["parameters"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name).cloned()).unwrap_or(Value::Null)
}

fn state(s: &mut Session) -> Value {
    run(s, "parameters.links", json!({}))["designs"][0].clone()
}

/// A fresh folder for one test, with `std/` and `parts/` in it.
fn folder(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-param-link-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("std")).unwrap();
    std::fs::create_dir_all(dir.join("parts")).unwrap();
    dir
}

/// The linked designs as the design file at `file` keeps them.
fn saved_paths(file: &Path) -> Vec<String> {
    let doc = solidcraft_io::read_design(&std::fs::read(file).unwrap()).unwrap();
    doc.linked_designs.into_iter().map(|d| d.path).collect()
}

/// Rows of a standards design's parameter table (CSV as `parameters.import` reads it): plain
/// values, expressions of other rows and an angle.
const STANDARD: &str = "name,unit,expression,comment
Clr_Slide,mm,0.20 mm,\"Sliding fit per side (keys, cradles)\"
Key_W,mm,4.0 mm,R/X divot width
Key_Ang,deg,45 deg,Ramp angle on key ends
KeyM_W,mm,Key_W - 2 * Clr_Slide,R/X male key width
Q_InsHole,mm,8.2 mm,1/4-20 insert hole diameter
Q_InsLen,mm,9.5 mm,1/4-20 insert length
Q_InsDepth,mm,Q_InsLen + 1.4 mm,1/4-20 insert hole depth
";

/// The standards design, saved at `path`, still open for editing.
fn standard(path: &Path) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.import", json!({"text": STANDARD}));
    run(&mut s, "file.save", json!({"path": path}));
    s
}

/// A design linking all of the standard at `std_file`, with an insert hole's worth of material:
/// a cylinder Q_InsHole across and Q_InsDepth tall.
fn linked_part(std_file: &Path) -> Session {
    let mut part = Session::default();
    run(&mut part, "parameters.link_design", json!({"path": std_file}));
    run(&mut part, "solid.cylinder", json!({"diameter": "Q_InsHole", "height": "Q_InsDepth"}));
    part
}

fn insert_volume(hole: f64, depth: f64) -> f64 {
    PI * (hole / 2.0).det_powi(2) * depth
}

#[test]
fn a_design_uses_the_standards_parameters_and_follows_them_on_update() {
    let dir = folder("follow");
    let std_file = dir.join("std").join("CC-STD-Interface.sc");
    let part_file = dir.join("parts").join("core.sc");
    let mut std = standard(&std_file);
    // Given a design that links the standard (all its user parameters, by default).
    let mut part = Session::default();
    run(&mut part, "file.save", json!({"path": part_file}));
    let linked = run(&mut part, "parameters.link_design", json!({"path": std_file}));
    assert_eq!((linked["design"].as_str(), linked["scope"].as_str()), (Some("../std/CC-STD-Interface.sc"), Some("all")), "{linked}");
    assert_eq!(linked["parameters"].as_array().map(Vec::len), Some(7), "{linked}");
    run(&mut part, "solid.cylinder", json!({"diameter": "Q_InsHole", "height": "Q_InsDepth"}));
    assert!(near(volume(&mut part), insert_volume(8.2, 10.9)), "{}", volume(&mut part));
    // The linked rows carry their values in their own units, worked out in the standard.
    let r = row(&mut part, "KeyM_W");
    assert_eq!((r["source"].as_str(), r["expression"].as_str()), (Some("linked"), Some("3.6 mm")), "{r}");
    let r = row(&mut part, "Key_Ang");
    assert!(r["expression"] == "45 deg" && close(r["value"].as_f64().unwrap_or(f64::NAN), 45.0), "{r}");
    assert_eq!(state(&mut part)["state"], "up_to_date");
    // When the standard's insert hole grows, the design says so and takes it on update.
    run(&mut std, "parameters.change", json!({"name": "Q_InsHole", "expression": "8.5 mm"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let st = state(&mut part);
    assert_eq!((st["state"].as_str(), &st["changed"]), (Some("out_of_date"), &json!(["Q_InsHole"])), "{st}");
    assert!(near(volume(&mut part), insert_volume(8.2, 10.9)), "the values stay until the design is updated");
    let up = run(&mut part, "parameters.update_links", json!({}));
    assert_eq!(up["updated"][0]["changed"], json!([{"name": "Q_InsHole", "from": "8.2 mm", "to": "8.5 mm"}]), "{up}");
    assert!(near(volume(&mut part), insert_volume(8.5, 10.9)), "{}", volume(&mut part));
    assert_eq!(state(&mut part)["state"], "up_to_date");
    assert_eq!(run(&mut part, "parameters.update_links", json!({}))["unchanged"], json!(["../std/CC-STD-Interface.sc"]));
    // An expression change upstream arrives as its new value; undo takes it back.
    run(&mut std, "parameters.change", json!({"name": "Q_InsLen", "expression": "8 mm"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    run(&mut part, "parameters.update_links", json!({"design": "CC-STD-Interface"}));
    assert!(near(volume(&mut part), insert_volume(8.5, 9.4)), "{}", volume(&mut part));
    run(&mut part, "edit.undo", json!({}));
    assert!(near(volume(&mut part), insert_volume(8.5, 10.9)), "{}", volume(&mut part));
    // Linked parameters are listed as their own kind, not as model parameters.
    let model = run(&mut part, "parameters.list", json!({"filter": "model"}));
    assert!(model["parameters"].as_array().unwrap().iter().all(|r| r["source"] != "linked"), "{model}");
    assert_eq!(run(&mut part, "parameters.list", json!({"filter": "linked"}))["count"], 7);
    assert_eq!(run(&mut part, "parameters.users", json!({"name": "Q_InsHole"}))["users"].as_array().map(Vec::len), Some(1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A linked value keeps 12 digits however small it is, written without an exponent, and a value
/// that went through millimetres (0.1 in, listed as its 2.54 mm) comes back as it was typed.
#[test]
fn small_values_arrive_in_a_linked_design_with_their_digits() {
    let dir = folder("small");
    let std_file = dir.join("std").join("small.sc");
    let mut std = Session::default();
    let rows = "name,unit,expression,comment\nEps,mm,8.854e-12 mm,\nGap,mm,1.234567e-6 mm,\nHole,mm,8.2 mm,\nPitch,in,0.1 in,\nNone,mm,0 mm,\nThird,mm,-1 mm / 3,\n";
    run(&mut std, "parameters.import", json!({"text": rows}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let mut part = Session::default();
    run(&mut part, "parameters.link_design", json!({"path": std_file}));
    for (name, text, value) in [
        ("Eps", "0.000000000008854 mm", 8.854e-12),
        ("Gap", "0.000001234567 mm", 1.234567e-6),
        ("Hole", "8.2 mm", 8.2),
        ("Pitch", "0.1 in", 2.54),
        ("None", "0 mm", 0.0),
        ("Third", "-0.333333333333 mm", -0.333333333333),
    ] {
        let r = row(&mut part, name);
        assert_eq!(r["expression"], text, "{r}");
        let got = r["value"].as_f64().unwrap_or(f64::NAN);
        assert!((got - value).abs() <= 1e-14 * value.abs(), "{name}: {got} against {value}");
    }
    assert_eq!(state(&mut part)["state"], "up_to_date");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every command that edits a parameter refuses a linked one: refused, the linked design's file
/// named, the design unchanged and no undo step.
#[test]
fn every_editing_command_refuses_a_linked_parameter() {
    let dir = folder("read-only");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let mut part = linked_part(&std_file);
    run(&mut part, "parameters.add", json!({"name": "Local", "expression": "Q_InsHole * 2"}));
    // A feature whose input is named after a linked parameter, as `timeline.add` would bring it.
    let mut feature = serde_json::to_value(&part.doc.features[0]).unwrap();
    feature["id"] = json!(0);
    feature["name"] = json!("Copy");
    feature["param_names"] = json!(["Q_InsHole", "Fresh"]);
    let cases = [
        ("parameters.change", json!({"name": "Q_InsHole", "expression": "9 mm"})),
        ("parameters.change", json!({"changes": {"Q_InsHole": "9 mm"}})),
        ("parameters.change", json!({"name": "Q_InsHole", "new_name": "Hole"})),
        ("parameters.change", json!({"delete": "Q_InsHole"})),
        ("parameters.add", json!({"name": "Q_InsHole", "expression": "9 mm"})),
        ("parameters.rename", json!({"name": "Q_InsHole", "new_name": "Hole"})),
        ("parameters.delete", json!({"name": "Q_InsHole"})),
        ("parameters.comment", json!({"name": "Q_InsHole", "comment": "mine"})),
        ("parameters.move", json!({"name": "Q_InsHole", "before": "Local"})),
        ("parameters.move", json!({"name": "Local", "after": "Q_InsHole"})),
        ("parameters.import", json!({"text": "name,expression\nQ_InsHole,9 mm\n"})),
        ("config.configure", json!({"params": ["Q_InsHole"]})),
    ];
    for (id, p) in cases {
        let (before, undo) = (part.doc.clone(), part.undo.len());
        let e = err(&mut part, id, p.clone());
        assert!(e.contains("linked design") && e.contains("standard.sc"), "{id} {p}: {e}");
        assert!(part.doc == before && part.undo.len() == undo, "{id} {p} changed the design");
    }
    // Taking a linked name for something else is refused too, as any name in use.
    for (id, p) in [
        ("parameters.rename", json!({"name": "Local", "new_name": "Key_W"})),
        ("timeline.add", json!({"feature": feature})),
        ("timeline.add", json!({"feature": {"kind": {"type": "box"}}, "params": [{"name": "Key_W", "expression": "1 mm", "unit": "mm"}]})),
    ] {
        let (before, undo) = (part.doc.clone(), part.undo.len());
        assert!(part.execute(id, &p).is_err(), "{id} {p}");
        assert!(part.doc == before && part.undo.len() == undo, "{id} {p} changed the design");
    }
    // A linked parameter can still be a favourite, and local parameters use it.
    run(&mut part, "parameters.favorite", json!({"name": "Q_InsHole"}));
    assert!(close(row(&mut part, "Local")["value"].as_f64().unwrap_or(f64::NAN), 16.4));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn favourites_come_in_alone_when_asked_for() {
    let dir = folder("favourites");
    let std_file = dir.join("std").join("standard.sc");
    let mut std = standard(&std_file);
    let mut part = Session::default();
    let e = err(&mut part, "parameters.link_design", json!({"path": std_file, "scope": "favorites"}));
    assert!(e.contains("favourite") && e.contains("all"), "{e}");
    for name in ["Q_InsHole", "Q_InsDepth"] {
        run(&mut std, "parameters.favorite", json!({"name": name}));
    }
    run(&mut std, "file.save", json!({"path": std_file}));
    let linked = run(&mut part, "parameters.link_design", json!({"path": std_file, "scope": "favorites"}));
    assert_eq!(linked["parameters"], json!(["Q_InsHole", "Q_InsDepth"]), "{linked}");
    // Its value is worked out in the standard, from a parameter that doesn't come in.
    assert_eq!(row(&mut part, "Q_InsDepth")["expression"], "10.9 mm");
    assert_eq!(row(&mut part, "Q_InsLen"), Value::Null);
    run(&mut std, "parameters.favorite", json!({"name": "Key_W"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    assert_eq!(run(&mut part, "parameters.update_links", json!({}))["updated"][0]["added"], json!(["Key_W"]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_name_this_design_already_uses_refuses_the_link_and_the_update() {
    let dir = folder("clash");
    let std_file = dir.join("std").join("standard.sc");
    let mut std = standard(&std_file);
    let mut part = Session::default();
    run(&mut part, "parameters.add", json!({"name": "Q_InsHole", "expression": "7 mm"}));
    run(&mut part, "parameters.add", json!({"name": "Wall", "expression": "2 mm"}));
    let before = part.doc.clone();
    let e = err(&mut part, "parameters.link_design", json!({"path": std_file}));
    assert!(e.contains("Q_InsHole") && !e.contains("Key_W"), "{e}");
    assert_eq!(part.doc, before);
    // Once linked, a new parameter there with a name used here keeps the design as it was.
    run(&mut part, "parameters.delete", json!({"name": "Q_InsHole"}));
    run(&mut part, "parameters.link_design", json!({"path": std_file}));
    run(&mut std, "parameters.add", json!({"name": "Wall", "expression": "3 mm"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let before = part.doc.clone();
    let e = err(&mut part, "parameters.update_links", json!({}));
    assert!(e.contains("Wall"), "{e}");
    assert_eq!(part.doc, before);
    // A second linked design may not bring a name the first one has.
    let other = dir.join("std").join("other.sc");
    standard(&other);
    let e = err(&mut part, "parameters.link_design", json!({"path": other}));
    assert!(e.contains("Q_InsHole"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_parameter_in_use_cant_vanish_on_update() {
    let dir = folder("vanish");
    let std_file = dir.join("std").join("standard.sc");
    let mut std = standard(&std_file);
    let mut part = linked_part(&std_file);
    run(&mut std, "parameters.rename", json!({"name": "Q_InsHole", "new_name": "Q_Hole"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let before = part.doc.clone();
    let e = err(&mut part, "parameters.update_links", json!({}));
    assert!(e.contains("Q_InsHole") && e.contains("no longer") && e.contains("renamed"), "{e}");
    assert_eq!(part.doc, before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A move of Edit Face can be a linked parameter: the top of a 10 mm cube raised by `lift` makes
/// 100 mm² times 10 mm and the lift, and follows the linked design on update. The parameter can't go
/// while the finished edit uses it, nor while an open one does: not by an update, a relink or an undo
/// of the link. Breaking the link leaves the edit with a parameter of its own.
#[test]
fn an_edit_faces_move_uses_a_linked_parameter() {
    let dir = folder("edit-face");
    let std_file = dir.join("std").join("standard.sc");
    let mut std = standard(&std_file);
    run(&mut std, "parameters.add", json!({"name": "lift", "expression": "2 mm"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let other = dir.join("std").join("other.sc");
    standard(&other);
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    run(&mut part, "parameters.link_design", json!({"path": std_file}));
    let opened = run(&mut part, "form.edit_face", json!({"face": [5, 5, 10], "body": "Box", "freeform": true}));
    let ids: Vec<usize> = (0..opened["points"].as_array().unwrap().len()).collect();
    run(&mut part, "form.edit_face.move", json!({"vertices": ids, "by": [0, 0, "lift"], "points": "control"}));

    // Open: nothing takes the parameter away.
    let before = part.doc.clone();
    let mut without = solidcraft_io::read_design(&std::fs::read(&std_file).unwrap()).map(Session::new).unwrap();
    run(&mut without, "parameters.delete", json!({"name": "lift"}));
    run(&mut without, "file.save", json!({"path": std_file}));
    for (id, params) in [("parameters.update_links", json!({})), ("parameters.relink", json!({"path": other})), ("edit.undo", json!({}))] {
        let e = err(&mut part, id, params);
        assert!(e.contains("`lift`") && e.contains("open Edit Face"), "{id}: {e}");
        assert_eq!(part.doc, before, "{id}");
    }
    run(&mut part, "form.prototype.commit", json!({}));
    assert!(close(volume(&mut part), 1200.0), "{}", volume(&mut part));

    // Finished: the edit is a user of the parameter, and follows it.
    assert_eq!(run(&mut part, "parameters.users", json!({"name": "lift"}))["users"].as_array().map(Vec::len), Some(1));
    let e = err(&mut part, "parameters.update_links", json!({}));
    assert!(e.contains("`lift` is no longer in the linked design"), "{e}");
    run(&mut without, "parameters.add", json!({"name": "lift", "expression": "5 mm"}));
    run(&mut without, "file.save", json!({"path": std_file}));
    let updated = run(&mut part, "parameters.update_links", json!({}));
    assert!(updated["errors"].as_array().is_none_or(Vec::is_empty), "{updated}");
    assert!(close(volume(&mut part), 1500.0), "{}", volume(&mut part));
    run(&mut part, "parameters.break_link", json!({}));
    run(&mut part, "parameters.change", json!({"name": "lift", "expression": "3 mm"}));
    assert!(close(volume(&mut part), 1300.0), "{}", volume(&mut part));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part pasted from another design keeps the move it was typed with when that names a linked
/// parameter: the parameter comes along as the design's own, with the value last read (9.5 mm), and the part
/// follows it.
#[test]
fn a_pasted_part_keeps_a_move_typed_with_a_linked_parameter() {
    let dir = folder("paste-move");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let mut source = Session::default();
    run(&mut source, "parameters.link_design", json!({"path": std_file}));
    let knob = run(&mut source, "component.create", json!({"name": "Knob", "grounded": false}));
    let kid = run(&mut source, "component.create", json!({"name": "Kid", "parent": knob["component"], "grounded": false}));
    run(&mut source, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "KidBox"}));
    run(&mut source, "component.activate", json!({"component": knob["component"]}));
    run(&mut source, "occurrence.move", json!({"occurrence": kid["occurrence"], "translate": [0, "Q_InsLen", 0]}));
    let occurrence = knob["occurrence"].as_u64().unwrap();
    let copy = crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occurrence]]).unwrap();
    let mut target = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Session::default() };
    let pasted = run(&mut target, "component.paste_from_design", json!({}));
    let placed =
        |s: &Session| s.doc.occurrences.iter().find(|o| !o.expressed_moves.is_empty()).map(|o| (o.expressed_moves[0].clone(), o.transform[3][1]));
    let Some((moved, y)) = placed(&target) else { panic!("the pasted part lost its move: {pasted}") };
    assert_eq!(moved.translate[1].as_deref(), Some("Q_InsLen"));
    assert_eq!(target.doc.param("Q_InsLen").map(|p| p.expr.as_str()), Some("9.5 mm"));
    run(&mut target, "parameters.change", json!({"name": "Q_InsLen", "expression": "12 mm"}));
    let after = placed(&target).map(|(_, y)| y).unwrap_or(f64::NAN);
    assert!(close(after - y, 2.5), "{y} to {after}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #4423: sheet metal and plastic rules are users of a parameter, linked ones too, so an update
/// that would take away a parameter a rule reads is refused, naming the rules, and changes nothing.
#[test]
fn a_parameter_a_rule_uses_cant_vanish_on_update() {
    let dir = folder("rules");
    let std_file = dir.join("std").join("standard.sc");
    let mut std = standard(&std_file);
    run(&mut std, "parameters.add", json!({"name": "gauge", "expression": "2 mm"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let mut part = Session::default();
    run(&mut part, "parameters.link_design", json!({"path": std_file}));
    run(&mut part, "sheet.manage_rules", json!({"name": "Steel", "thickness": "gauge", "active": true}));
    run(&mut part, "plastic.manage_rules", json!({"name": "Housing", "clearance": "gauge / 10"}));
    let users = run(&mut part, "parameters.users", json!({"name": "gauge"}));
    assert_eq!(users["users"].as_array().map(Vec::len), Some(2), "the sheet metal thickness and the plastic clearance: {users}");
    run(&mut std, "parameters.delete", json!({"name": "gauge"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let before = part.doc.clone();
    let e = err(&mut part, "parameters.update_links", json!({}));
    assert!(e.contains("gauge") && e.contains("no longer"), "{e}");
    assert!(e.contains("sheet metal rule Steel") && e.contains("plastic rule Housing"), "{e}");
    assert_eq!(part.doc, before);
    assert_eq!(row(&mut part, "gauge")["source"], "linked", "the parameter is still there");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_design_file_keeps_relative_paths_and_opens_without_its_linked_design() {
    let dir = folder("missing");
    let std_file = dir.join("std").join("standard.sc");
    let part_file = dir.join("parts").join("core.sc");
    standard(&std_file);
    // Linked before the design has a file: the file keeps the path relative to where it's saved.
    let mut part = linked_part(&std_file);
    run(&mut part, "file.save", json!({"path": part_file}));
    assert_eq!(saved_paths(&part_file), ["../std/standard.sc"]);
    // Reopened, the design is as it was; opening checks only that the file is there.
    let mut back = Session::default();
    let opened = run(&mut back, "doc.open", json!({"path": part_file}));
    assert!(opened.get("warnings").is_none(), "{opened}");
    assert!(near(volume(&mut back), insert_volume(8.2, 10.9)));
    assert_eq!(state(&mut back)["state"], "up_to_date");
    // A copy of the whole folder elsewhere (another computer's synced folder) finds its standard.
    let moved = std::env::temp_dir().join(format!("solidcraft-param-link-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&moved);
    for sub in ["std", "parts"] {
        std::fs::create_dir_all(moved.join(sub)).unwrap();
    }
    // The file the link resolves to is the canonical one (on macOS the temp folder sits behind `/private`).
    let moved = moved.canonicalize().unwrap();
    std::fs::copy(&std_file, moved.join("std").join("standard.sc")).unwrap();
    std::fs::copy(&part_file, moved.join("parts").join("core.sc")).unwrap();
    let mut copy = Session::default();
    run(&mut copy, "doc.open", json!({"path": moved.join("parts").join("core.sc")}));
    let st = state(&mut copy);
    assert_eq!((st["state"].as_str(), st["file"].as_str()), (Some("up_to_date"), moved.join("std").join("standard.sc").to_str()), "{st}");
    // Without the standard it still opens on the values last read, and says the file is missing.
    std::fs::remove_file(&std_file).unwrap();
    let mut gone = Session::default();
    let opened = run(&mut gone, "doc.open", json!({"path": part_file}));
    assert!(opened["warnings"][0].as_str().is_some_and(|w| w.contains("standard.sc")), "{opened}");
    assert!(near(volume(&mut gone), insert_volume(8.2, 10.9)));
    assert_eq!(state(&mut gone)["state"], "missing");
    let before = gone.doc.clone();
    let e = err(&mut gone, "parameters.update_links", json!({}));
    assert!(e.contains("standard.sc"), "{e}");
    assert_eq!(gone.doc, before);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&moved);
}

/// The desktop app saves on a copy and adopts it; Save As into another folder, then undo past it,
/// still saves the linked design's path right (#5354 review).
#[test]
fn save_as_on_a_copy_and_undo_keep_the_link() {
    let dir = folder("save-as");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let first = dir.join("parts").join("core.sc");
    let mut part = linked_part(&std_file);
    run(&mut part, "file.save", json!({"path": first}));
    run(&mut part, "parameters.add", json!({"name": "Local", "expression": "2 mm"}));
    // Save As into a deeper folder, the way the desktop app does it.
    std::fs::create_dir_all(dir.join("parts").join("sub")).unwrap();
    let second = dir.join("parts").join("sub").join("core.sc");
    let mut copy = part.scratch();
    copy.path.clone_from(&part.path);
    run(&mut copy, "file.save", json!({"path": second}));
    part.adopt_save(&copy);
    assert_eq!(saved_paths(&second), ["../../std/standard.sc"]);
    // Undo past the Save As brings back the earlier design; saving it still finds the standard.
    run(&mut part, "edit.undo", json!({}));
    run(&mut part, "file.save", json!({"path": second}));
    assert_eq!(saved_paths(&second), ["../../std/standard.sc"]);
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": second}));
    assert_eq!(state(&mut back)["state"], "up_to_date");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A merged file holding a user parameter and a linked one of the same name opens: the model
/// uses the design's own value, as an edit would change it, and opening says so.
#[test]
fn a_file_holding_a_clash_opens_and_says_so() {
    let dir = folder("clash-file");
    let std_file = dir.join("std").join("standard.sc");
    let part_file = dir.join("parts").join("core.sc");
    standard(&std_file);
    let mut part = linked_part(&std_file);
    run(&mut part, "file.save", json!({"path": part_file}));
    // As a merge could leave it: Q_InsHole is this design's own (6 mm) and linked (8.2 mm).
    let mut doc = solidcraft_io::read_design(&std::fs::read(&part_file).unwrap()).unwrap();
    doc.params.push(solidcraft_doc::Param { name: "Q_InsHole".into(), expr: "6 mm".into(), unit: "mm".into(), comment: String::new(), model: false });
    std::fs::write(&part_file, solidcraft_io::write_design(&doc).unwrap()).unwrap();
    let mut back = Session::default();
    let opened = run(&mut back, "doc.open", json!({"path": part_file}));
    let warnings = opened["warnings"].to_string();
    assert!(warnings.contains("Q_InsHole") && warnings.contains("this design's own is used"), "{opened}");
    assert!(near(volume(&mut back), insert_volume(6.0, 10.9)), "{}", volume(&mut back));
    assert_eq!(row(&mut back, "Q_InsHole")["source"], "user");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Extract to File (#5113) takes a component that uses linked parameters into its own design:
/// the new design links the same standard, relative to its own folder, and builds the same body.
#[test]
fn an_extracted_component_keeps_its_linked_parameters() {
    let dir = folder("extract");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let mut asm = Session::default();
    run(&mut asm, "file.save", json!({"path": dir.join("asm.sc")}));
    run(&mut asm, "parameters.link_design", json!({"path": std_file}));
    run(&mut asm, "component.create", json!({"name": "Insert"}));
    run(&mut asm, "solid.cylinder", json!({"diameter": "Q_InsHole", "height": "Q_InsDepth", "body_name": "Insert"}));
    run(&mut asm, "component.activate", json!({"component": 0}));
    let before = volume(&mut asm);
    let file = dir.join("parts").join("insert.sc");
    run(&mut asm, "component.extract", json!({"component": "Insert", "path": file}));
    assert_eq!(saved_paths(&file), ["../std/standard.sc"]);
    let mut part = Session::default();
    let opened = run(&mut part, "doc.open", json!({"path": file}));
    assert!(opened.get("warnings").is_none(), "{opened}");
    assert_eq!(state(&mut part)["state"], "up_to_date");
    assert!(near(volume(&mut part), insert_volume(8.2, 10.9)));
    assert!(near(volume(&mut asm), before));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn relink_points_a_linked_design_at_its_new_file() {
    let dir = folder("relink");
    let std_file = dir.join("std").join("standard.sc");
    let mut std = standard(&std_file);
    let mut part = linked_part(&std_file);
    // The standard moves and changes: the old file is missing, then Relink reads the new one.
    let moved = dir.join("std").join("standard-v2.sc");
    run(&mut std, "parameters.change", json!({"name": "Q_InsHole", "expression": "8.5 mm"}));
    run(&mut std, "file.save", json!({"path": moved}));
    std::fs::remove_file(&std_file).unwrap();
    assert_eq!(state(&mut part)["state"], "missing");
    for bad in [json!({"path": dir.join("std").join("notes.txt")}), json!({"path": dir.join("std").join("none.sc")}), json!({})] {
        let before = part.doc.clone();
        assert!(part.execute("parameters.relink", &bad).is_err(), "{bad}");
        assert_eq!(part.doc, before);
    }
    let r = run(&mut part, "parameters.relink", json!({"path": moved}));
    assert_eq!(r["changed"], json!([{"name": "Q_InsHole", "from": "8.2 mm", "to": "8.5 mm"}]), "{r}");
    assert!(near(volume(&mut part), insert_volume(8.5, 10.9)));
    assert_eq!(state(&mut part)["state"], "up_to_date");
    // A design that lacks a parameter in use here can't take its place.
    let bare = dir.join("std").join("bare.sc");
    let mut b = Session::default();
    run(&mut b, "parameters.add", json!({"name": "Other", "expression": "1 mm"}));
    run(&mut b, "file.save", json!({"path": bare}));
    let e = err(&mut part, "parameters.relink", json!({"path": bare}));
    assert!(e.contains("Q_InsHole"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_design_cant_link_itself_or_close_a_loop() {
    let dir = folder("loop");
    let a_file = dir.join("std").join("a.sc");
    let b_file = dir.join("parts").join("b.sc");
    let mut a = standard(&a_file);
    let e = err(&mut a, "parameters.link_design", json!({"path": a_file}));
    assert!(e.contains("own"), "{e}");
    // b links a; a may not then link b, directly or through c.
    let mut b = Session::default();
    run(&mut b, "parameters.add", json!({"name": "B_only", "expression": "1 mm"}));
    run(&mut b, "file.save", json!({"path": b_file}));
    run(&mut b, "parameters.link_design", json!({"path": a_file}));
    run(&mut b, "file.save", json!({"path": b_file}));
    let e = err(&mut a, "parameters.link_design", json!({"path": b_file}));
    assert!(e.contains("loop"), "{e}");
    let c_file = dir.join("parts").join("c.sc");
    let mut c = Session::default();
    run(&mut c, "parameters.add", json!({"name": "C_only", "expression": "1 mm"}));
    run(&mut c, "file.save", json!({"path": c_file}));
    run(&mut c, "parameters.link_design", json!({"path": b_file}));
    run(&mut c, "file.save", json!({"path": c_file}));
    let e = err(&mut a, "parameters.link_design", json!({"path": c_file}));
    assert!(e.contains("loop"), "{e}");
    assert!(a.doc.linked_designs.is_empty());
    let e = err(&mut b, "parameters.link_design", json!({"path": a_file}));
    assert!(e.contains("already"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn outside_an_agents_folders_is_a_state_not_a_failure() {
    let dir = folder("scope");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let mut part = linked_part(&std_file);
    let scope = solidcraft_io::vfs::PathScope::new([dir.join("parts")]);
    solidcraft_io::vfs::scoped(Some(scope), || {
        assert_eq!(state(&mut part)["state"], "not_allowed");
        assert!(part.execute("parameters.update_links", &json!({})).is_err());
    });
    assert_eq!(state(&mut part)["state"], "up_to_date");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn break_link_keeps_the_values_as_user_parameters() {
    let dir = folder("break");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let mut part = linked_part(&std_file);
    let broken = run(&mut part, "parameters.break_link", json!({}));
    assert_eq!(broken["parameters"].as_array().map(Vec::len), Some(7), "{broken}");
    assert!(part.doc.linked_designs.is_empty());
    let r = row(&mut part, "Q_InsDepth");
    assert_eq!(
        (r["source"].as_str(), r["expression"].as_str(), r["comment"].as_str()),
        (Some("user"), Some("10.9 mm"), Some("1/4-20 insert hole depth"))
    );
    assert!(near(volume(&mut part), insert_volume(8.2, 10.9)));
    run(&mut part, "parameters.change", json!({"name": "Q_InsHole", "expression": "6 mm"}));
    assert!(near(volume(&mut part), insert_volume(6.0, 10.9)));
    assert!(err(&mut part, "parameters.break_link", json!({})).contains("links no parameters"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Break Link on an inserted part brings its history in, so the parameters the part takes from
/// its linked design come along as the assembly's own, renamed where the name is taken.
#[test]
fn breaking_a_component_link_brings_the_linked_parameters_its_features_use() {
    let dir = folder("component-break");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let part_file = dir.join("parts").join("insert.sc");
    let mut part = linked_part(&std_file);
    run(&mut part, "file.save", json!({"path": part_file}));
    for (own, name) in [(None, "Q_InsHole"), (Some("20 mm"), "Q_InsHole_2")] {
        let mut asm = Session::default();
        if let Some(own) = own {
            run(&mut asm, "parameters.add", json!({"name": "Q_InsHole", "expression": own}));
        }
        let component = run(&mut asm, "component.insert_design", json!({"path": part_file}))["component"].clone();
        let before = volume(&mut asm);
        assert!(near(before, insert_volume(8.2, 10.9)), "{before}");
        let broken = run(&mut asm, "component.break_link", json!({"component": component}));
        assert!(broken["features"].as_array().is_some_and(|f| !f.is_empty()), "its history comes in: {broken}");
        assert!(!broken.to_string().contains("couldn't be brought in"), "{broken}");
        let names = broken["parameters"].as_array().cloned().unwrap_or_default();
        assert!(names.len() == 2 && names.contains(&json!(name)) && names.contains(&json!("Q_InsDepth")), "only the ones it uses: {broken}");
        assert!(close(volume(&mut asm), before), "{} {before}", volume(&mut asm));
        let r = row(&mut asm, name);
        assert_eq!(
            (r["source"].as_str(), r["expression"].as_str(), r["comment"].as_str()),
            (Some("user"), Some("8.2 mm"), Some("1/4-20 insert hole diameter"))
        );
        // The features follow it, as they followed the standard in the part.
        run(&mut asm, "parameters.change", json!({"name": name, "expression": "6 mm"}));
        assert!(near(volume(&mut asm), insert_volume(6.0, 10.9)), "{}", volume(&mut asm));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Breaking the link to a standard whose parameters lie in a namespace brings the namespace too,
/// so they can be edited and the design opens without a warning.
#[test]
fn break_link_brings_the_namespace_of_a_qualified_parameter() {
    let dir = folder("break-namespace");
    let std_file = dir.join("std").join("standard.sc");
    let mut std = Session::default();
    run(&mut std, "parameters.group.create", json!({"name": "pcb", "namespace": true}));
    run(&mut std, "parameters.add", json!({"name": "pcb.width", "expression": "20 mm"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let mut part = Session::default();
    run(&mut part, "parameters.link_design", json!({"path": std_file}));
    run(&mut part, "solid.cylinder", json!({"diameter": "pcb.width", "height": "10 mm"}));
    assert!(near(volume(&mut part), insert_volume(20.0, 10.0)));
    assert_eq!(run(&mut part, "parameters.break_link", json!({}))["parameters"], json!(["pcb.width"]));
    run(&mut part, "parameters.change", json!({"name": "pcb.width", "expression": "30 mm"}));
    let file = dir.join("parts").join("part.sc");
    run(&mut part, "file.save", json!({"path": file}));
    let mut again = Session::default();
    let opened = run(&mut again, "doc.open", json!({"path": file}));
    assert!(opened.get("warnings").is_none(), "{opened}");
    assert!(near(volume(&mut again), insert_volume(30.0, 10.0)), "{}", volume(&mut again));
    run(&mut again, "parameters.change", json!({"name": "pcb.width", "expression": "25 mm"}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_exported_script_links_the_same_design_first() {
    let dir = folder("script");
    let std_file = dir.join("std").join("standard.sc");
    standard(&std_file);
    let mut part = linked_part(&std_file);
    run(&mut part, "parameters.add", json!({"name": "Twice", "expression": "Q_InsHole * 2"}));
    // A sheet-metal rule reads its thickness when it is made: the link has to come before it.
    run(&mut part, "sheet.manage_rules", json!({"name": "Std", "thickness": "Key_W", "bend_radius": "2 mm", "k_factor": 0.5, "active": true}));
    let script = run(&mut part, "timeline.export_script", json!({}));
    let steps = script["script"]["commands"].as_array().cloned().unwrap_or_default();
    assert_eq!(steps.first().map(|s| &s["command"]), Some(&json!("parameters.link_design")), "{script}");
    // Replayed into a new design, it builds the same thing.
    let mut replay = Session::default();
    for step in &steps {
        run(&mut replay, step["command"].as_str().unwrap_or_default(), step["params"].clone());
    }
    assert!(close(volume(&mut replay), volume(&mut part)));
    assert_eq!(row(&mut replay, "Twice")["value"], json!(16.4));
    assert!(replay.doc.sheet.rules.iter().any(|r| r.name == "Std" && r.thickness == "Key_W"), "{:?}", replay.doc.sheet.rules);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hostile_link_params_never_panic() {
    let mut s = Session::default();
    for (id, p) in [
        ("parameters.link_design", json!({})),
        ("parameters.link_design", json!({"path": 7})),
        ("parameters.link_design", json!({"path": ""})),
        ("parameters.link_design", json!({"path": "x".repeat(5000)})),
        ("parameters.link_design", json!({"path": "/no/such/design.sc"})),
        ("parameters.link_design", json!({"path": "/no/such/design.step"})),
        ("parameters.link_design", json!({"path": "/no/such/design.sc", "scope": "some"})),
        ("parameters.link_design", json!({"path": format!("{}x.sc", "../".repeat(64))})),
        ("parameters.update_links", json!({})),
        ("parameters.update_links", json!({"design": 5})),
        ("parameters.update_links", json!({"design": ""})),
        ("parameters.relink", json!({"path": "/no/such/design.sc"})),
        ("parameters.break_link", json!({"design": "nothing"})),
        ("parameters.break_link", json!({"design": null})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
    }
    assert_eq!(run(&mut s, "parameters.links", json!({})), json!({"designs": []}));
    assert!(s.doc.linked_designs.is_empty() && s.doc.params.is_empty());
}

#[test]
fn update_and_relink_switch_the_configuration_rules_that_read_a_linked_value() {
    let dir = folder("rule-switch");
    let std_file = dir.join("std").join("standard.sc");
    let small_file = dir.join("std").join("small.sc");
    let mut std = standard(&std_file);
    let mut part = linked_part(&std_file);
    let peg = run(
        &mut part,
        "solid.box",
        json!({"length": 2, "width": 2, "height": 2, "corner": [20, 0, 0], "operation": "new", "body_name": "peg", "name": "peg"}),
    )["feature"]
        .as_u64()
        .unwrap();
    // Rules need a configuration table; a linked parameter can't be one of its columns.
    run(&mut part, "parameters.add", json!({"name": "Variant", "expression": "0", "unit": ""}));
    run(&mut part, "config.configure", json!({"params": ["Variant"]}));
    // The peg goes when the insert hole is 8.4 mm or more, and comes back below that.
    run(
        &mut part,
        "config.rule",
        json!({"rules": [
            {"id": "off", "name": "No peg for big inserts", "enabled": true,
             "condition": {"type": "parameter", "parameter": "Q_InsHole", "operator": "ge", "expression": "8.4 mm"},
             "effect": {"type": "drive_suppression", "feature": peg, "value": true}},
            {"id": "on", "name": "Peg for small inserts", "enabled": true,
             "condition": {"type": "parameter", "parameter": "Q_InsHole", "operator": "lt", "expression": "8.4 mm"},
             "effect": {"type": "drive_suppression", "feature": peg, "value": false}}
        ]}),
    );
    let suppressed = |s: &Session| s.doc.features.iter().find(|f| f.id == peg).map(|f| f.suppressed);
    assert_eq!(suppressed(&part), Some(false));
    // Update brings in 8.5 mm: the rule switches the peg off, as an edit here would.
    run(&mut std, "parameters.change", json!({"name": "Q_InsHole", "expression": "8.5 mm"}));
    run(&mut std, "file.save", json!({"path": std_file}));
    let up = run(&mut part, "parameters.update_links", json!({}));
    assert_eq!(up["switched"], json!([{"feature": peg, "name": "peg", "suppressed": true}]), "{up}");
    assert_eq!(suppressed(&part), Some(true));
    assert!(part.model.state().body("peg").is_none());
    // Relinked to a standard with a small insert, it comes back.
    run(&mut std, "parameters.change", json!({"name": "Q_InsHole", "expression": "8.0 mm"}));
    run(&mut std, "file.save", json!({"path": small_file}));
    let re = run(&mut part, "parameters.relink", json!({"path": small_file}));
    assert_eq!(re["switched"], json!([{"feature": peg, "name": "peg", "suppressed": false}]), "{re}");
    assert_eq!(suppressed(&part), Some(false));
    assert!(part.model.state().body("peg").is_some());
    // An update that changes nothing switches nothing.
    assert!(run(&mut part, "parameters.update_links", json!({})).get("switched").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
