//! The material a Frame Member or an Endplate Connector gives its bodies (`Feature::material`).

use super::*;
use solidcraft_doc::{FeatureMaterial, MaterialSource};

const S355: &str = "S355J2";
const S275: &str = "S275JR";
/// 1.4016 stainless, copied from the library SolidCraft comes with.
const ENTRY: &str = "solidcraft.builtin/material-1-4016";

fn steels(s: &mut Session) {
    run(s, "material.create", json!({"name": S355, "density_g_cm3": 7.8}));
    run(s, "material.create", json!({"name": S275, "density_g_cm3": 7.9}));
}

fn sketch(s: &mut Session, name: &str, y: i32) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.line", json!({"points": [[0, y], [2500, y]]}));
    run(s, "sketch.finish", json!({}));
}

/// `frame.member`'s parameters for the frame `name`, an SHS 100x100x5 along its sketch's line.
fn member(name: &str, body: &str, more: Value) -> Value {
    let mut p = json!({"sketch": format!("{name} path"), "profile": {"size": "SHS 100x100x5"}, "name": name, "body_name": body});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

fn add_frame(s: &mut Session, name: &str, body: &str, y: i32, more: Value) -> u64 {
    sketch(s, &format!("{name} path"), y);
    run(s, "frame.member", member(name, body, more))["feature"].as_u64().unwrap()
}

/// A design with the two steels and `Frame`, whose tube is `T`, of `material`.
fn frame(material: Value) -> (Session, u64) {
    let mut s = Session::default();
    steels(&mut s);
    let id = add_frame(&mut s, "Frame", "T", 0, json!({"material": material}));
    (s, id)
}

/// The end of `body` at `x`, as the view picks it.
fn end(s: &Session, body: &str, x: f64) -> Value {
    let b = s.model.state().body(body).unwrap().body.clone();
    let i = (0..b.face_count()).find(|i| b.planar_face(*i).is_some_and(|pl| pl.normal().x.abs() > 0.999 && (pl.origin.x - x).abs() < 1e-6)).unwrap();
    let bb = b.outline_bounds();
    json!({"body": body, "index": i, "face": [x, (bb.min.y + bb.max.y) / 2.0 + 47.5, 0]})
}

fn connector(s: &mut Session, faces: Vec<Value>, more: Value) -> u64 {
    let mut p = json!({"faces": faces, "direction": "outward", "name": "Plates"});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    run(s, "frame.end_plate", p)["feature"].as_u64().unwrap()
}

/// Each body's material as `inspect.measure` gives it.
fn materials(s: &mut Session) -> std::collections::BTreeMap<String, String> {
    let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
    bodies.as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().into(), b["material"].as_str().unwrap().into())).collect()
}

fn mass(s: &mut Session, body: &str) -> f64 {
    let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
    bodies.as_array().unwrap().iter().find(|b| b["name"] == body).unwrap()["mass_g"].as_f64().unwrap() / 1000.0
}

fn all_are(s: &mut Session, bodies: usize, material: &str) {
    let got = materials(s);
    assert!(got.len() == bodies && got.values().all(|m| m == material), "{bodies} of {material}: {got:?}");
}

fn redefine(s: &mut Session, id: u64, command: &str, params: Value) -> Value {
    run(s, "timeline.redefine", json!({"feature": id, "command": command, "params": params}))
}

fn set_frame(s: &mut Session, id: u64, material: Value) {
    redefine(s, id, "frame.member", member("Frame", "T", json!({"material": material})));
}

fn cut_at(s: &mut Session, x: i32) {
    run(s, "solid.box", json!({"length": 20, "width": 200, "height": 200, "corner": [x, -100, -100], "operation": "cut"}));
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    let before = s.doc.clone();
    let error = s.execute(id, &p).unwrap_err().to_string();
    assert_eq!(s.doc, before, "{id} {error}: nothing changed");
    error
}

fn folder(case: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-materials-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ------------------------------------------------------------------------------------------------
// No rebuild, and the note of where each body comes from
// ------------------------------------------------------------------------------------------------

#[test]
fn changing_a_frames_material_evaluates_no_step() {
    let (mut s, id) = frame(Value::Null);
    let faces = vec![end(&s, "T", 0.0)];
    connector(&mut s, faces, json!({}));
    assert!((mass(&mut s, "T") - 6.04).abs() < 0.01);
    let before = s.model.recomputed;
    set_frame(&mut s, id, json!(S355));
    assert_eq!(s.model.recomputed, before, "no step is evaluated for a material");
    assert!((mass(&mut s, "T") - 36.53).abs() < 0.01);
    assert_eq!(materials(&mut s)["EP-1.1"], S355);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(materials(&mut s)["T"], solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(s.model.recomputed, before);
}

#[test]
fn a_reopened_design_keeps_its_masses() {
    let (mut s, _) = frame(json!(S355));
    let faces = vec![end(&s, "T", 0.0)];
    connector(&mut s, faces, json!({}));
    cut_at(&mut s, 1000);
    let bodies = s.model.state().bodies.len();
    all_are(&mut s, bodies, S355);
    let doc = || solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let saved = s.model.saved(&s.doc).unwrap();
    let mut opened = [Session::new(doc()), Session::opened(doc(), Some(&saved))];
    for s in &mut opened {
        assert!(!s.is_dirty(), "opening it changes nothing");
        all_are(s, bodies, S355);
    }
    assert_eq!(opened[1].model.recomputed, 0, "taken as saved");
}

#[test]
fn the_view_shown_while_rebuilding_has_the_material() {
    let (mut s, _) = frame(json!(S355));
    cut_at(&mut s, 1000);
    let saved = s.model.saved(&s.doc).unwrap();
    let doc = || solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    for shown in [Session::provisional_from(doc(), &saved), Session::provisional_showing(doc(), &saved)] {
        let shown = shown.unwrap();
        let bodies = shown.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert_eq!(bodies.len(), 2);
        assert!(bodies.iter().all(|b| shown.doc.body_material(b) == S355), "{bodies:?}");
    }
}

#[test]
fn a_linked_design_saved_without_bodies_keeps_its_material() {
    let dir = folder("linked");
    let (part, top) = (dir.join("part.sc"), dir.join("top.sc"));
    let (mut s, _) = frame(json!(S355));
    let faces = vec![end(&s, "T", 0.0)];
    connector(&mut s, faces, json!({}));
    run(&mut s, "file.save", json!({"path": &part}));
    let mut asm = Session::default();
    run(&mut asm, "component.insert_design", json!({"path": &part, "name": "Frame"}));
    all_are(&mut asm, 2, S355);
    run(&mut asm, "file.save", json!({"path": &top, "linked_bodies": false}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &top}));
    all_are(&mut opened, 2, S355);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A saved model from before origins were does not say which frame a piece is of: the first
/// material set there evaluates the design once, and the pieces follow.
#[test]
fn a_material_set_in_an_older_design_reaches_its_split_pieces() {
    let (mut s, id) = frame(Value::Null);
    cut_at(&mut s, 1000);
    let mut saved = s.model.saved(&s.doc).unwrap();
    saved.records.as_object_mut().unwrap().remove("body_origin_records");
    for body in saved.records["model_bodies"].as_array_mut().unwrap() {
        body.as_object_mut().unwrap().remove("origin");
    }
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut old = Session::opened(doc, Some(&saved));
    assert_eq!(old.model.recomputed, 0);
    all_are(&mut old, 2, solidcraft_doc::DEFAULT_MATERIAL);
    assert_eq!(old.model.recomputed, 0, "nothing is evaluated while no step has a material");
    set_frame(&mut old, id, json!(S355));
    all_are(&mut old, 2, S355);
    let once = old.model.recomputed;
    assert!(once > 0);
    set_frame(&mut old, id, json!(S275));
    all_are(&mut old, 2, S275);
    assert_eq!(old.model.recomputed, once, "only once");
}

// ------------------------------------------------------------------------------------------------
// Pieces, Default and going back to the frame
// ------------------------------------------------------------------------------------------------

#[test]
fn a_split_tube_follows_its_frame() {
    for split in [false, true] {
        let (mut s, id) = frame(json!(S355));
        if split {
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut line"}));
            run(&mut s, "sketch.line", json!({"points": [[1000, -200], [1000, 200]], "ids": ["cut"]}));
            let sketch = s.doc.features.last().unwrap().id;
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.split_body", json!({"body": "T", "sketch": sketch, "line": "cut"}));
        } else {
            cut_at(&mut s, 1000);
        }
        all_are(&mut s, 2, S355);
        set_frame(&mut s, id, json!(S275));
        cut_at(&mut s, 2000);
        all_are(&mut s, 3, S275);
        assert!(s.doc.materials.is_empty(), "split {split}: {:?}", s.doc.materials);
    }
}

/// As every design saved before: the tube's own material, given to one half, is not the other's.
#[test]
fn an_old_split_tube_with_steel_on_one_half_is_unchanged() {
    let (mut s, _) = frame(Value::Null);
    cut_at(&mut s, 1000);
    run(&mut s, "material.assign", json!({"bodies": ["T"], "material": "Steel"}));
    let got = materials(&mut s);
    assert_eq!(got["T"], "Steel");
    assert_eq!(got.values().filter(|m| *m == solidcraft_doc::DEFAULT_MATERIAL).count(), 1, "{got:?}");
}

#[test]
fn a_split_tube_with_its_own_material_gives_it_to_the_piece() {
    let (mut s, id) = frame(json!(S355));
    run(&mut s, "material.assign", json!({"bodies": ["T"], "material": "Steel"}));
    cut_at(&mut s, 1000);
    all_are(&mut s, 2, "Steel");
    set_frame(&mut s, id, json!(S275));
    all_are(&mut s, 2, "Steel");
}

#[test]
fn default_given_to_a_frames_tube_is_kept() {
    let (mut s, id) = frame(Value::Null);
    let r = run(&mut s, "material.assign", json!({"bodies": ["T"], "material": "Default"}));
    assert_eq!(r["material"], solidcraft_doc::DEFAULT_MATERIAL);
    set_frame(&mut s, id, json!(S355));
    all_are(&mut s, 1, solidcraft_doc::DEFAULT_MATERIAL);
}

#[test]
fn follow_puts_a_tube_back() {
    let (mut s, id) = frame(json!(S355));
    run(&mut s, "material.assign", json!({"bodies": ["T"], "material": "Steel"}));
    let r = run(&mut s, "material.assign", json!({"bodies": ["T"], "follow": true}));
    assert_eq!((&r["material"], &r["bodies"]), (&json!(S355), &json!(["T"])));
    assert!(s.doc.materials.is_empty());
    assert_eq!(s.doc.material_source("T"), Some(MaterialSource::Step(id)));
    run(&mut s, "edit.undo", json!({}));
    all_are(&mut s, 1, "Steel");
}

#[test]
fn follow_is_refused_for_a_body_with_nothing_to_follow() {
    let (mut s, _) = frame(json!(S355));
    solid_box(&mut s, "Block");
    run(&mut s, "material.assign", json!({"bodies": ["T", "Block"], "material": "Steel"}));
    let e = refused(&mut s, "material.assign", json!({"bodies": ["T", "Block"], "follow": true}));
    assert!(e.contains("Block") && !e.contains("`T`"), "{e}");
    for more in [json!({"material": "Steel"}), json!({"entry": ENTRY}), json!({"material": "Steel", "entry": ENTRY})] {
        let mut p = json!({"bodies": ["T"], "follow": true});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let e = refused(&mut s, "material.assign", p);
        assert!(e.contains("give `material`, `entry` or `follow`, not several"), "{e}");
    }
    let e = refused(&mut s, "material.assign", json!({"bodies": ["T"], "follow": false}));
    assert!(e.contains("`material` must be a material name"), "{e}");
}

fn solid_box(s: &mut Session, name: &str) {
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 500, 0], "body_name": name, "operation": "new_body"}));
}

#[test]
fn a_default_cell_in_a_configuration_column_is_kept() {
    let (mut s, _) = frame(json!(S355));
    let table = run(&mut s, "config.configure", json!({"materials": ["T"]}));
    let first = s.doc.configs.rows[0].clone();
    assert_eq!(first.cells[0].as_str(), S355, "the material in force: {table}");
    let key = s.doc.config_key(&s.doc.configs.columns[0]);
    run(&mut s, "config.row", json!({"name": "Bare", "values": {key: "Default"}}));
    run(&mut s, "config.activate", json!({"row": "Bare"}));
    all_are(&mut s, 1, solidcraft_doc::DEFAULT_MATERIAL);
    run(&mut s, "config.activate", json!({"row": first.name}));
    all_are(&mut s, 1, S355);
    assert!((mass(&mut s, "T") - 36.53).abs() < 0.01);
}

// ------------------------------------------------------------------------------------------------
// The two commands
// ------------------------------------------------------------------------------------------------

#[test]
fn a_frame_takes_a_material_by_name_and_by_entry() {
    let mut s = Session::default();
    steels(&mut s);
    sketch(&mut s, "Frame path", 0);
    // As `material.assign` reads a name: letter case and spaces at either end don't matter.
    let r = run(&mut s, "frame.member", member("Frame", "T", json!({"material": " s355j2 "})));
    assert_eq!((&r["material"], r.get("entry")), (&json!(S355), None), "{r}");
    sketch(&mut s, "Other path", 500);
    let r = run(&mut s, "frame.member", member("Other", "U", json!({"entry": ENTRY})));
    assert_eq!((&r["entry"], r.get("reused")), (&json!(ENTRY), None), "{r}");
    let copied = s.doc.user_materials.last().unwrap().clone();
    assert!(copied.origin.is_some());
    assert_eq!(r["material"], json!(copied.name));
    assert_eq!(materials(&mut s)["U"], copied.name);
}

#[test]
fn a_new_connector_follows_its_member_and_null_leaves_it_unset() {
    let (mut s, id) = frame(json!(S355));
    let faces = vec![end(&s, "T", 0.0)];
    let ep = connector(&mut s, faces, json!({}));
    assert_eq!(s.doc.feature(ep).unwrap().material, Some(FeatureMaterial::Member));
    let faces = vec![end(&s, "T", 2500.0)];
    let unset = connector(&mut s, faces, json!({"material": null, "name": "Unset"}));
    assert_eq!(s.doc.feature(unset).unwrap().material, None);
    set_frame(&mut s, id, json!(S275));
    let got = materials(&mut s);
    assert_eq!((got["EP-1.1"].as_str(), got["EP-2.1"].as_str()), (S275, solidcraft_doc::DEFAULT_MATERIAL));
}

#[test]
fn a_line_and_an_end_added_later_have_the_material() {
    let (mut s, _) = frame(json!(S355));
    let ends = vec![end(&s, "T", 0.0)];
    let ep = connector(&mut s, ends.clone(), json!({"material": S275}));
    run(&mut s, "sketch.edit", json!({"sketch": "Frame path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 1000], [2500, 1000]]}));
    run(&mut s, "sketch.finish", json!({}));
    let got = materials(&mut s);
    assert_eq!(got.values().filter(|m| *m == S355).count(), 2, "{got:?}");
    let both = vec![ends[0].clone(), end(&s, "T", 2500.0)];
    redefine(&mut s, ep, "frame.end_plate", json!({"faces": both, "direction": "outward"}));
    let got = materials(&mut s);
    assert_eq!((got["EP-1.1"].as_str(), got["EP-1.2"].as_str()), (S275, S275));
}

#[test]
fn redefine_without_a_material_keeps_it() {
    let (mut s, id) = frame(json!(S355));
    let r = redefine(&mut s, id, "frame.member", member("Frame", "T", json!({"angle": 45})));
    assert_eq!(r["material"], S355, "{r}");
    all_are(&mut s, 1, S355);
    let r = redefine(&mut s, id, "frame.member", member("Frame", "T", json!({"material": null})));
    assert_eq!(r.get("material"), None, "{r}");
    assert_eq!(s.doc.feature(id).unwrap().material, None);
    // A connector's too, not set as well as set: left out never turns it to its member's.
    set_frame(&mut s, id, json!(S355));
    let ends = vec![end(&s, "T", 0.0)];
    let ep = connector(&mut s, ends.clone(), json!({"material": null}));
    redefine(&mut s, ep, "frame.end_plate", json!({"faces": ends, "direction": "outward", "bolt": 12}));
    assert_eq!(s.doc.feature(ep).unwrap().material, None);
    redefine(&mut s, ep, "frame.end_plate", json!({"faces": ends, "direction": "outward", "material": "member"}));
    assert_eq!(s.doc.feature(ep).unwrap().material, Some(FeatureMaterial::Member));
}

#[test]
fn setting_a_library_material_is_one_undo_step() {
    let (mut s, id) = frame(json!(S355));
    let before = s.doc.clone();
    let r = redefine(&mut s, id, "frame.member", member("Frame", "T", json!({"entry": ENTRY})));
    assert_eq!(r["entry"], ENTRY);
    assert_eq!(s.doc.user_materials.len(), 3);
    let name = s.doc.user_materials[2].name.clone();
    all_are(&mut s, 1, &name);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
    run(&mut s, "edit.redo", json!({}));
    all_are(&mut s, 1, &name);
}

#[test]
fn a_failed_frame_leaves_no_library_material_behind() {
    let mut s = Session::default();
    sketch(&mut s, "Frame path", 0);
    refused(&mut s, "frame.member", member("Frame", "T", json!({"entry": ENTRY, "lines": ["no such line"]})));
    refused(&mut s, "frame.member", member("Frame", "T", json!({"entry": ENTRY, "angle": "1/0"})));
    let id = run(&mut s, "frame.member", member("Frame", "T", json!({})))["feature"].as_u64().unwrap();
    let params = member("Frame", "T", json!({"entry": ENTRY, "angle": "1/0"}));
    refused(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.member", "params": params}));
    assert!(s.doc.user_materials.is_empty());
}

#[test]
fn split_and_pasted_connectors_keep_the_material() {
    let (mut s, id) = frame(json!(S355));
    let faces = vec![end(&s, "T", 0.0), end(&s, "T", 2500.0)];
    let ep = connector(&mut s, faces, json!({"material": S275}));
    run(&mut s, "frame.end_plate.split", json!({"feature": ep, "ends": [2]}));
    let split = s.doc.features.last().unwrap();
    assert!(split.id != ep && split.material == Some(FeatureMaterial::Named(S275.into())), "{:?}", split.material);
    let got = materials(&mut s);
    assert_eq!(got.values().filter(|m| *m == S275).count(), 2, "{got:?}");
    let split = s.doc.features.last().unwrap().id;
    for (features, translate) in [(json!([split]), [0, 0, 0]), (json!(["Frame path", id]), [0, 1000, 0])] {
        run(&mut s, "timeline.copy", json!({"features": features}));
        let pasted = run(&mut s, "timeline.paste", json!({"translate": translate}));
        assert_eq!(pasted["errors"], json!([]), "{pasted}");
    }
    let got = materials(&mut s);
    assert_eq!(got.values().filter(|m| *m == S275).count(), 3, "{got:?}");
    assert_eq!(got.values().filter(|m| *m == S355).count(), 2, "{got:?}");
}

#[test]
fn step_material_hostile_params_never_panic() {
    let (mut s, id) = frame(json!(S355));
    run(&mut s, "material.create", json!({"name": "member", "density_g_cm3": 1.0}));
    let faces = vec![end(&s, "T", 0.0)];
    let long = "x".repeat(100_000);
    let bad = [
        (json!({"material": "Unobtainium"}), "unknown material"),
        (json!({"material": 5}), "`material`"),
        (json!({"material": [S355]}), "`material`"),
        (json!({"material": ""}), "unknown material"),
        (json!({"material": long}), "unknown material"),
        (json!({"entry": 5}), "`entry`"),
        (json!({"entry": "nowhere/nothing"}), "nowhere/nothing"),
        (json!({"entry": long}), "`entry`"),
        (json!({"material": S355, "entry": ENTRY}), "give `material` or `entry`, not both"),
    ];
    let mut tried = 0;
    for (more, why) in bad.iter().chain([&(json!({"material": "member"}), "member")]) {
        let params = member("Frame", "T", more.clone());
        for e in [
            refused(&mut s, "frame.member", params.clone()),
            refused(&mut s, "timeline.redefine", json!({"feature": id, "command": "frame.member", "params": params})),
        ] {
            assert!(e.contains(why) && e.len() < 2000, "{why}: {}", &e[..e.len().min(300)]);
            tried += 1;
        }
    }
    assert_eq!(tried, 20);
    for (more, why) in &bad {
        let mut p = json!({"faces": faces, "direction": "outward"});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let e = refused(&mut s, "frame.end_plate", p);
        assert!(e.contains(why) && e.len() < 2000, "{why}: {}", &e[..e.len().min(300)]);
    }
    // On a connector `member` is each plate's member, never the design's material of that name.
    let ep = connector(&mut s, faces, json!({"material": "member"}));
    assert_eq!(s.doc.feature(ep).unwrap().material, Some(FeatureMaterial::Member));
}

// ------------------------------------------------------------------------------------------------
// Materials in use, linked designs, paste and extract
// ------------------------------------------------------------------------------------------------

#[test]
fn a_material_only_a_frame_uses_is_in_use() {
    let (mut s, id) = frame(json!(S355));
    let e = refused(&mut s, "material.delete", json!({"material": S355}));
    assert!(e.contains("Frame") && e.contains("give `replace`"), "{e}");
    run(&mut s, "material.edit", json!({"material": S355, "name": "S355J2H"}));
    assert_eq!(s.doc.feature(id).unwrap().material, Some(FeatureMaterial::Named("S355J2H".into())));
    all_are(&mut s, 1, "S355J2H");
    let r = run(&mut s, "material.delete", json!({"material": "S355J2H", "replace": S275}));
    assert_eq!((&r["features"], &r["bodies"]), (&json!(["Frame"]), &json!([])), "{r}");
    all_are(&mut s, 1, S275);
    run(&mut s, "material.delete", json!({"material": S275, "replace": "Default"}));
    assert_eq!(s.doc.feature(id).unwrap().material, None, "Default leaves the frame not set");
    assert!(s.doc.user_materials.is_empty());
}

/// Copied into another design that has another material of the name, the frame has its own: the
/// numbered copy.
#[test]
fn a_frame_pasted_into_another_design_brings_its_material() {
    let mut s = Session::default();
    steels(&mut s);
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    add_frame(&mut s, "Frame", "T", 0, json!({"material": S355}));
    let faces = vec![end(&s, "T", 0.0)];
    connector(&mut s, faces, json!({}));
    let occurrence = s.doc.occurrence_of(part).unwrap().id;
    let all: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let copy = crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap();
    let mut target = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Session::default() };
    run(&mut target, "material.create", json!({"name": S355, "density_g_cm3": 1.0}));
    run(&mut target, "component.paste_from_design", json!({}));
    let got = materials(&mut target);
    assert!(got.len() == 2 && got.values().all(|m| m != S355 && m.starts_with(S355)), "{got:?}");
    assert!((mass(&mut target, "T") - 36.53).abs() < 0.01);
    assert_eq!(target.doc.user_materials.len(), 2, "one copy, for both steps");
    // Inside the design, Paste New keeps the name.
    run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 2000, 0]}));
    all_are(&mut s, 4, S355);
    let _ = all;
}

#[test]
fn an_extracted_frame_keeps_its_material() {
    let dir = folder("extract");
    let file = dir.join("frame.sc");
    let mut s = Session::default();
    steels(&mut s);
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    add_frame(&mut s, "Frame", "T", 0, json!({"material": S355}));
    run(&mut s, "component.extract", json!({"component": part, "path": &file}));
    all_are(&mut s, 1, S355);
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &file}));
    all_are(&mut opened, 1, S355);
    assert!(opened.doc.features.iter().any(|f| f.material == Some(FeatureMaterial::Named(S355.into()))));
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------------------------------------------
// Where steps become plain bodies, and scripts
// ------------------------------------------------------------------------------------------------

/// Four tubes and their plates: `A` in S355 with a plate that follows it; `B` in S275 with a plate
/// whose connector is not set; `C`, of a frame in S355, weighed as `Default` itself; `D`, of a
/// frame that is not set, in Steel itself.
fn mixed() -> Session {
    let mut s = Session::default();
    steels(&mut s);
    add_frame(&mut s, "A", "A", 0, json!({"material": S355}));
    let faces = vec![end(&s, "A", 0.0)];
    connector(&mut s, faces, json!({"name": "Follows"}));
    add_frame(&mut s, "B", "B", 500, json!({"material": S275}));
    let faces = vec![end(&s, "B", 0.0)];
    connector(&mut s, faces, json!({"name": "Unset", "material": null}));
    add_frame(&mut s, "C", "C", 1000, json!({"material": S355}));
    run(&mut s, "material.assign", json!({"bodies": ["C"], "material": "Default"}));
    add_frame(&mut s, "D", "D", 1500, json!({}));
    run(&mut s, "material.assign", json!({"bodies": ["D"], "material": "Steel"}));
    let default = solidcraft_doc::DEFAULT_MATERIAL;
    let want = [("A", S355), ("B", S275), ("C", default), ("D", "Steel"), ("EP-1.1", S355), ("EP-2.1", default)];
    let got = materials(&mut s);
    assert_eq!(got.iter().map(|(b, m)| (b.as_str(), m.as_str())).collect::<Vec<_>>(), want);
    s
}

/// Each body's mass in grams, to the milligram.
fn masses(s: &mut Session) -> std::collections::BTreeMap<String, f64> {
    let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
    let round = |v: &Value| (v.as_f64().unwrap() * 1e3).round() / 1e3;
    bodies.as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().into(), round(&b["mass_g"]))).collect()
}

#[test]
fn remove_history_keeps_each_mass() {
    let mut s = mixed();
    let before = masses(&mut s);
    // The plates first: a tube a connector still picks keeps its history.
    for body in ["EP-1.1", "A", "EP-2.1", "B", "C", "D"] {
        run(&mut s, "body.remove_history", json!({"body": body}));
        assert_eq!(masses(&mut s), before, "without {body}'s history");
    }
}

#[test]
fn a_flattened_package_keeps_each_mass() {
    let dir = folder("package");
    let mut s = mixed();
    run(&mut s, "file.save", json!({"path": dir.join("mixed.sc")}));
    let flat = dir.join("flat.sc");
    run(&mut s, "file.package", json!({"path": &flat, "keep_history": false}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &flat}));
    assert_eq!(masses(&mut opened), masses(&mut s));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tube moved into a component is copied with it as a plain body: the frame stays outside.
#[test]
fn a_frozen_paste_keeps_each_mass() {
    let (mut s, _) = frame(json!(S355));
    let part = run(&mut s, "component.from_bodies", json!({"bodies": ["T"], "name": "Part"}));
    let part = part["component"].as_u64().or_else(|| part["components"][0]["component"].as_u64()).unwrap_or_else(|| panic!("{part}"));
    all_are(&mut s, 1, S355);
    let copied = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 2000, 0]}));
    assert_eq!(copied["frozen_bodies"], json!(["T"]), "{copied}");
    all_are(&mut s, 2, S355);
}

/// A body this version builds otherwise is kept as it was saved, a plain body of the same material.
#[test]
fn a_body_kept_on_opening_keeps_its_mass() {
    let (mut s, _) = frame(json!(S355));
    let mut other = Session::default();
    steels(&mut other);
    sketch(&mut other, "Frame path", 0);
    let mut p = member("Frame", "T", json!({"material": S355}));
    p["profile"] = json!({"size": "SHS 80x80x5"});
    run(&mut other, "frame.member", p);
    let want = masses(&mut other);
    let saved = other.model.saved(&other.doc).unwrap();
    let said = crate::cmd::open_saved_model::keep_saved_model(&mut s, &saved);
    assert!(s.doc.find_feature("T Saved Model").is_some(), "{said:?}");
    all_are(&mut s, 1, S355);
    assert_eq!(masses(&mut s), want);
}

#[test]
fn an_exported_script_gives_the_same_masses() {
    let mut s = mixed();
    let script = run(&mut s, "timeline.export_script", json!({}))["script"].clone();
    let mut replayed = Session::default();
    replayed.run_script(&script).unwrap();
    assert_eq!(masses(&mut replayed), masses(&mut s));
    assert_eq!(materials(&mut replayed), materials(&mut s));
    let set = |s: &Session| s.doc.features.iter().map(|f| f.material.clone()).collect::<Vec<_>>();
    assert_eq!(set(&replayed), set(&s));
}

// ------------------------------------------------------------------------------------------------
// Designs saved before
// ------------------------------------------------------------------------------------------------

/// A design from before steps had a material, plates on steel tubes included, weighs what it did.
#[test]
fn designs_saved_before_step_materials_keep_every_mass() {
    let mut s = Session::default();
    add_frame(&mut s, "Frame", "T", 0, json!({}));
    let faces = vec![end(&s, "T", 0.0), end(&s, "T", 2500.0)];
    connector(&mut s, faces, json!({"material": null}));
    cut_at(&mut s, 1000);
    run(&mut s, "material.assign", json!({"bodies": ["T"], "material": "Steel"}));
    let mut json: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(json["features"].as_array().unwrap().iter().all(|f| f.get("material").is_none()), "not set is not saved");
    // As the last release saves it: its own format, without the note of pending changes.
    json["format"] = json!("solidcraft/104");
    json.as_object_mut().unwrap().remove("format_pending");
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&json.to_string()).unwrap());
    let got = materials(&mut opened);
    assert_eq!(got["T"], "Steel");
    assert_eq!(got.values().filter(|m| *m == solidcraft_doc::DEFAULT_MATERIAL).count(), 3, "{got:?}");
    assert_eq!(masses(&mut opened), masses(&mut s));
}

// ------------------------------------------------------------------------------------------------
// Where the design is evaluated without a command of its own, and bodies that are not there now
// ------------------------------------------------------------------------------------------------

/// `Frame` with the rows Full, which has it and weighs `T` as `Default`, and Bare, without it.
fn rows() -> Session {
    let (mut s, id) = frame(json!(S355));
    run(&mut s, "config.configure", json!({"materials": ["T"], "features": [id]}));
    let columns = s.doc.configs.columns.clone();
    let key = |material: bool| {
        let c = columns.iter().find(|c| matches!(c, solidcraft_doc::config::Column::Material(_)) == material).unwrap();
        s.doc.config_key(c)
    };
    let (tube, step) = (key(true), key(false));
    run(&mut s, "config.row", json!({"name": "Full", "values": {tube.clone(): "Default", step.clone(): "false"}}));
    run(&mut s, "config.row", json!({"name": "Steel", "values": {tube.clone(): S355, step.clone(): "false"}}));
    run(&mut s, "config.row", json!({"name": "Bare", "values": {tube: "Default", step: "true"}}));
    s
}

#[test]
fn a_linked_configuration_that_adds_the_frame_has_its_material() {
    let dir = folder("linked-row");
    let part = dir.join("part.sc");
    let (mut s, id) = frame(json!(S355));
    run(&mut s, "config.configure", json!({"features": [id]}));
    let key = s.doc.config_key(&s.doc.configs.columns[0]);
    run(&mut s, "config.row", json!({"name": "Braced", "values": {key.clone(): "false"}}));
    run(&mut s, "config.row", json!({"name": "Bare", "values": {key: "true"}}));
    run(&mut s, "config.activate", json!({"row": "Bare"}));
    assert!(s.model.state().bodies.is_empty());
    run(&mut s, "file.save", json!({"path": &part}));
    let mut asm = Session::default();
    run(&mut asm, "component.insert_design", json!({"path": &part, "configuration": "Braced"}));
    all_are(&mut asm, 1, S355);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_frames_sketch_left_without_finish_keeps_the_material() {
    let (mut s, _) = frame(json!(S355));
    let path = s.doc.find_feature("Frame path").unwrap().id;
    for prepared in [false, true] {
        run(&mut s, "sketch.edit", json!({"sketch": path}));
        s.sketching_view = Some(1);
        s.prepare_view_close(1).unwrap();
        let undo = s.undo.len();
        if prepared {
            let ready = s.ahead().refresh_sketch_model(solidcraft_doc::display_quality::DisplayQuality::Normal).unwrap();
            assert!(s.accept_refreshed_sketch_model(ready));
            assert_eq!(s.doc.body_material("T"), S355, "taken from the prepared model");
        }
        all_are(&mut s, 1, S355);
        assert_eq!(s.undo.len(), undo, "reading the masses is no undo step");
    }
}

#[test]
fn a_default_cell_survives_a_row_without_the_frame() {
    let mut s = rows();
    for row in ["Full", "Bare", "Full", "Steel", "Bare", "Full"] {
        run(&mut s, "config.activate", json!({"row": row}));
    }
    all_are(&mut s, 1, solidcraft_doc::DEFAULT_MATERIAL);
    run(&mut s, "config.activate", json!({"row": "Steel"}));
    all_are(&mut s, 1, S355);
}

#[test]
fn default_on_a_tube_survives_while_its_frame_is_rolled_back() {
    let (mut s, _) = frame(json!(S355));
    run(&mut s, "material.assign", json!({"bodies": ["T"], "material": S275}));
    let all = s.doc.features.len();
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "material.delete", json!({"material": S275, "replace": "Default"}));
    let script = run(&mut s, "timeline.export_script", json!({}))["script"].clone();
    let mut replayed = Session::default();
    replayed.run_script(&script).unwrap();
    for s in [&mut s, &mut replayed] {
        run(s, "timeline.rollback", json!({"position": all}));
        all_are(s, 1, solidcraft_doc::DEFAULT_MATERIAL);
    }
}

#[test]
fn a_design_given_its_first_frame_after_reopening_opens_as_saved() {
    let reopen = |s: &Session| {
        let saved = s.model.saved(&s.doc).unwrap();
        Session::opened(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), Some(&saved))
    };
    let mut s = Session::default();
    steels(&mut s);
    sketch(&mut s, "Frame path", 0);
    let mut s = reopen(&s);
    run(&mut s, "frame.member", member("Frame", "T", json!({"material": S355})));
    let mut again = reopen(&s);
    assert_eq!(again.model.recomputed, 0, "taken as saved");
    all_are(&mut again, 1, S355);
}

#[test]
fn a_frame_from_a_broken_link_follows_its_material() {
    let dir = folder("broken-link");
    let part = dir.join("part.sc");
    for material in [json!(S355), Value::Null] {
        let (mut s, _) = frame(material);
        run(&mut s, "file.save", json!({"path": &part, "overwrite": true}));
        let mut asm = Session::default();
        steels(&mut asm);
        let link = run(&mut asm, "component.insert_design", json!({"path": &part}))["component"].clone();
        let out = run(&mut asm, "component.break_link", json!({"component": link}));
        assert_eq!(out["history"], true, "{out}");
        let id = asm.doc.find_feature("Frame").unwrap().id;
        let path = asm.doc.features.iter().find(|f| f.name.starts_with("Frame path")).unwrap().id;
        let mut p = member("Frame", "T", json!({"material": S275}));
        p["sketch"] = json!(path);
        redefine(&mut asm, id, "frame.member", p);
        all_are(&mut asm, 1, S275);
    }
    // A material given to the linked tube in this design is this design's: it stays.
    let mut asm = Session::default();
    steels(&mut asm);
    let link = run(&mut asm, "component.insert_design", json!({"path": &part}))["component"].clone();
    run(&mut asm, "material.assign", json!({"bodies": ["T"], "material": S275}));
    run(&mut asm, "component.break_link", json!({"component": link}));
    all_are(&mut asm, 1, S275);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undoing_a_new_frame_takes_its_library_material_too() {
    let mut s = Session::default();
    sketch(&mut s, "Frame path", 0);
    let before = s.doc.clone();
    run(&mut s, "frame.member", member("Frame", "T", json!({"entry": ENTRY})));
    assert_eq!(s.doc.user_materials.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before);
}

/// A configuration saved before steps had a material says `Default` for a copy with none of its own:
/// the copy still has its tube's. Where the frame has a material, `Default` is that.
#[test]
fn an_older_default_cell_on_a_copied_tube_leaves_it_following() {
    for (of_frame, of_tube, want) in [(Value::Null, Some(S275), S275), (json!(S355), None, solidcraft_doc::DEFAULT_MATERIAL)] {
        let (mut s, _) = frame(of_frame);
        if let Some(material) = of_tube {
            run(&mut s, "material.assign", json!({"bodies": ["T"], "material": material}));
        }
        run(&mut s, "solid.move", json!({"bodies": ["T"], "translate": [0, 500, 0], "copy": true}));
        let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "T").unwrap();
        run(&mut s, "config.configure", json!({"materials": [copy]}));
        let column = s.doc.configs.columns[0].clone();
        let key = s.doc.config_key(&column);
        run(&mut s, "config.row", json!({"name": "Old", "values": {key: "Default"}}));
        run(&mut s, "config.activate", json!({"row": "Old"}));
        assert_eq!(materials(&mut s)[&copy], want);
        assert_eq!(s.doc.config_current(&column).as_deref(), Some("Default"), "the row is as it says");
    }
}

/// `Default` for a copy of a frame's tube is kept in a row taken while the frame is suppressed, as in
/// one taken with it built; a copy of any other body goes on following it.
#[test]
fn a_default_cell_on_a_copied_tube_survives_a_row_without_its_frame() {
    let (mut s, id) = frame(json!(S355));
    solid_box(&mut s, "Block");
    run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": S275}));
    let mut copy = |of: &str, y: i32| {
        let r = run(&mut s, "solid.move", json!({"bodies": [of], "translate": [0, y, 0], "copy": true}));
        r["created_bodies"][0].as_str().unwrap().to_string()
    };
    let (tube, block) = (copy("T", 1000), copy("Block", 2000));
    run(&mut s, "config.configure", json!({"materials": [tube, block], "features": [id]}));
    let columns = s.doc.configs.columns.clone();
    let cells = |s: &Session, suppressed: &str| -> Value {
        let value =
            |c: &solidcraft_doc::config::Column| if matches!(c, solidcraft_doc::config::Column::Material(_)) { "Default" } else { suppressed };
        columns.iter().map(|c| (s.doc.config_key(c), json!(value(c)))).collect::<serde_json::Map<_, _>>().into()
    };
    let (full, bare) = (cells(&s, "false"), cells(&s, "true"));
    run(&mut s, "config.row", json!({"name": "Full", "values": full}));
    run(&mut s, "config.row", json!({"name": "Bare", "values": bare}));
    for row in ["Full", "Bare", "Bare", "Full"] {
        run(&mut s, "config.activate", json!({"row": row}));
    }
    let got = materials(&mut s);
    assert_eq!((got[&tube].as_str(), got[&block].as_str()), (solidcraft_doc::DEFAULT_MATERIAL, S275), "{got:?}");
    assert_eq!(got["T"], S355);
}

/// Every command that edits a frame says the material it has.
#[test]
fn trimming_a_frame_and_taking_a_tube_out_reply_its_material() {
    let mut s = Session::default();
    steels(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [2500, 0], [2500, 1000]]}));
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "frame.member", member("Frame", "T", json!({"material": S355})));
    let trimmed = run(&mut s, "frame.multi_trim", json!({"feature": made["feature"], "members": ["l1", "l2"], "kind": "butt"}));
    assert_eq!(trimmed["material"], S355, "{trimmed}");
    let fewer = run(&mut s, "frame.remove_member", json!({"members": [{"feature": made["feature"], "line": "l2"}]}));
    assert_eq!(fewer["material"], S355, "{fewer}");
}

/// Copied, then its material renamed or deleted: the paste has what was copied, its material too.
#[test]
fn a_pasted_frame_brings_back_a_material_the_design_no_longer_has() {
    for (command, params) in
        [("material.edit", json!({"material": S355, "name": "Renamed"})), ("material.delete", json!({"material": S355, "replace": S275}))]
    {
        let (mut s, id) = frame(json!(S355));
        run(&mut s, "timeline.copy", json!({"features": ["Frame path", id]}));
        run(&mut s, command, params);
        let pasted = run(&mut s, "timeline.paste", json!({"translate": [0, 1000, 0]}));
        assert_eq!(pasted["errors"], json!([]), "{pasted}");
        let new = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "T").unwrap();
        assert!((mass(&mut s, &new) - 36.53).abs() < 0.01, "{command}: {}", mass(&mut s, &new));
        assert_eq!(materials(&mut s)[&new], S355, "{command}");
    }
}

/// `{"named": ...}` names a material whatever it is called: one called `member` can't be told from a
/// connector following its members otherwise.
#[test]
fn a_material_called_member_is_given_as_named() {
    let (mut s, id) = frame(json!(S355));
    run(&mut s, "material.create", json!({"name": "Member", "density_g_cm3": 2.0}));
    let called = Some(FeatureMaterial::Named("Member".into()));
    let faces = vec![end(&s, "T", 0.0)];
    let ep = connector(&mut s, faces, json!({"material": {"named": "member"}}));
    assert_eq!(s.doc.feature(ep).unwrap().material, called);
    set_frame(&mut s, id, json!({"named": "Member"}));
    assert_eq!(s.doc.feature(id).unwrap().material, called);
    all_are(&mut s, 2, "Member");
    set_frame(&mut s, id, json!({"named": S275}));
    assert_eq!(s.doc.feature(id).unwrap().material, Some(FeatureMaterial::Named(S275.into())));
    for wrong in [json!({}), json!({"named": 5}), json!({"named": null}), json!({"name": S355}), json!({"named": S355, "more": 1})] {
        let e = refused(&mut s, "frame.member", member("Frame", "T", json!({"material": wrong})));
        assert!(e.contains("`material`"), "{e}");
    }
    let e = refused(&mut s, "frame.member", member("Frame", "T", json!({"material": {"named": "Unobtainium"}})));
    assert!(e.contains("unknown material"), "{e}");
}

/// Two frames' tubes copied and joined where they touch nothing: each piece is made of what its own
/// tube was, also with the tubes the join used up gone from the model.
#[test]
fn a_joined_pattern_of_two_frames_keeps_each_ones_material() {
    let (mut s, _) = frame(json!(S355));
    add_frame(&mut s, "Second", "B", 1000, json!({"material": S355}));
    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": S275}));
    let row = json!({"bodies": ["T", "B"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 3000, "join": true});
    run(&mut s, "solid.pattern.rectangular", row);
    let mut rows: Vec<(i64, String)> = Vec::new();
    for b in run(&mut s, "inspect.measure", json!({}))["bodies"].as_array().unwrap() {
        let y = |end: &str| b["bbox"][end][1].as_f64().unwrap();
        rows.push((((y("min") + y("max")) / 2.0).round() as i64, b["material"].as_str().unwrap().into()));
    }
    rows.sort();
    assert_eq!(rows, [(0, S355), (1000, S275), (3000, S355), (4000, S275)].map(|(y, m)| (y, m.to_string())));
}
