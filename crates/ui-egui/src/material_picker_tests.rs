use serde_json::json;

use super::*;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, apply_commands, for_feature, preview_commands};
use crate::scenario::Harness;

const ENTRY: &str = "solidcraft.builtin/material-s355j2";

fn run(h: &mut Harness, command: &str, params: Value) -> Value {
    let r = h.call("engine.execute", json!({"command": command, "params": params}));
    assert_eq!(r["ok"], true, "{command}: {r}");
    r["result"].clone()
}

/// Two steels, and a frame `F1` of one 300 mm post `T1` along Z, of `material`.
fn design(material: Value) -> Harness {
    let mut h = Harness::new();
    run(&mut h, "material.create", json!({"name": "Grade A", "density_g_cm3": 7.8}));
    run(&mut h, "material.create", json!({"name": "Grade B", "density_g_cm3": 7.7}));
    post(&mut h, 1, material);
    h
}

fn post(h: &mut Harness, n: i32, material: Value) {
    let (path, x) = (format!("P{n}"), 100 * (n - 1));
    run(h, "sketch.create", json!({"plane": "XY", "name": path}));
    run(h, "sketch.options", json!({"sketch_3d": true}));
    run(h, "sketch.line3d", json!({"points": [[x, 0, 0], [x, 0, 300]]}));
    run(h, "sketch.finish", json!({}));
    let profile = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    run(h, "frame.member", json!({"sketch": path, "name": format!("F{n}"), "body_name": format!("T{n}"), "profile": profile, "material": material}));
}

/// Picks the top ends of `posts` and starts an Endplate Connector on them.
fn connector(h: &mut Harness, posts: &[i32]) {
    let faces: Vec<Value> =
        posts.iter().map(|n| json!({"type": "face", "body": format!("T{n}"), "point": [100.0 * f64::from(n - 1) + 18.5, 0.0, 300.0]})).collect();
    run(h, "select.set", json!({"items": faces}));
    let r = h.call("ui.start", json!({"command": "frame.end_plate"}));
    assert!(h.app.dialog.is_some(), "{r}");
    h.frames_after_preview(30);
}

fn feature(app: &SolveApp, name: &str) -> u64 {
    app.session.doc.find_feature(name).unwrap().id
}

fn edit(h: &mut Harness, name: &str) {
    let id = feature(&h.app, name);
    let r = h.call("ui.editFeature", json!({"feature": id}));
    assert!(h.app.dialog.is_some(), "{r}");
    h.frames_after_preview(30);
}

fn setting(d: &mut Dialog) -> &mut Setting {
    match &mut d.kind {
        Kind::Frame(m) => &mut m.material,
        Kind::EndPlate(k) => &mut k.material,
        k => panic!("{k:?}"),
    }
}

fn choose(h: &mut Harness, choice: Choice) {
    setting(h.app.dialog.as_mut().unwrap()).choice = choice;
    h.frames_after_preview(30);
}

fn ok(h: &mut Harness) {
    h.app.dialog.as_mut().unwrap().confirm = true;
    h.frames_after_preview(60);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
}

/// The step's parameters as OK sends them.
fn sent(h: &Harness) -> Value {
    let (id, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    if id == "timeline.redefine" { p["params"].clone() } else { p }
}

fn click(h: &mut Harness, at: egui::Pos2) {
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
}

fn material(h: &Harness, body: &str) -> String {
    h.app.session.doc.body_material(body)
}

fn named(name: &str) -> Choice {
    Choice::Named(name.into())
}

#[test]
fn the_list_has_the_settings_the_designs_materials_the_picks_and_the_library() {
    let mut h = design(Value::Null);
    let of = |h: &Harness, member| options(&h.app.session, member);
    let first = of(&h, true);
    assert_eq!((first[0].key.as_str(), first[1].key.as_str()), ("member", "none"));
    assert_eq!((first[2].label.as_str(), first[2].detail.as_str(), first[2].heading.as_str()), ("Grade A", "7.80 g/cm³", "In this design"));
    assert_eq!(of(&h, false)[0].key, "none", "a frame has no member to follow");
    let steel = |rows: &[GroupedOption]| rows.iter().filter(|r| r.key == format!("entry:{ENTRY}")).cloned().collect::<Vec<_>>();
    let listed = steel(&first);
    assert_eq!((listed.len(), listed[0].heading.as_str()), (1, "Library"));
    assert!(listed[0].detail.contains("yield 355 MPa"), "{listed:?}");
    // The materials SolidCraft always has are named, not copied.
    assert!(first.iter().any(|r| r.key == "name:Steel" && r.heading == "Library"));
    // Starred: once, above the library's.
    run(&mut h, "library.entry.favorite", json!({"entry": ENTRY, "favorite": true}));
    let starred = steel(&of(&h, false));
    assert_eq!((starred.len(), starred[0].heading.as_str()), (1, "Starred and recent"));
    // Copied into the design: only there.
    run(&mut h, "material.assign", json!({"bodies": ["T1"], "entry": ENTRY}));
    let rows = of(&h, false);
    assert!(steel(&rows).is_empty());
    assert!(rows.iter().any(|r| r.label == "S355J2" && r.heading == "In this design"));
    // Rows of one heading come together, so each heading shows once.
    let mut headings: Vec<_> = rows.iter().map(|r| r.heading.clone()).collect();
    headings.dedup();
    assert_eq!(headings.len(), headings.iter().collect::<std::collections::BTreeSet<_>>().len(), "{headings:?}");
}

#[test]
fn a_first_frame_is_not_set_and_the_next_has_the_last_frames_material() {
    let mut h = design(json!("Grade A"));
    h.call("ui.start", json!({"command": "frame.member"}));
    assert_eq!(setting(h.app.dialog.as_mut().unwrap()).choice, named("Grade A"));
    let mut empty = Harness::new();
    empty.call("ui.start", json!({"command": "frame.member"}));
    let choice = setting(empty.app.dialog.as_mut().unwrap()).choice.clone();
    assert_eq!(choice, Choice::NotSet);
    let (current, note) = shown(&empty.app.session, &choice, &[]);
    assert_eq!((current.as_str(), note.as_str()), ("Not set", "Not set: weighed as Default, 1.29 g/cm³"));
}

#[test]
fn an_edit_sends_the_material_only_when_it_changed() {
    let mut h = design(json!("Grade A"));
    edit(&mut h, "F1");
    assert!(sent(&h).get("material").is_none());
    choose(&mut h, named("Grade B"));
    assert_eq!(sent(&h)["material"], "Grade B");
    choose(&mut h, Choice::NotSet);
    assert_eq!(sent(&h).get("material"), Some(&Value::Null));
    choose(&mut h, named("Grade B"));
    ok(&mut h);
    assert_eq!(material(&h, "T1"), "Grade B");
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(material(&h, "T1"), "Grade A");
}

#[test]
fn a_missing_material_is_named_and_does_not_stop_another_edit() {
    let mut h = design(json!("Grade A"));
    let id = feature(&h.app, "F1");
    h.app.session.doc_mut().feature_mut(id).unwrap().material = Some(FeatureMaterial::Named("Gone".into()));
    edit(&mut h, "F1");
    let (current, note) = shown(&h.app.session, &named("Gone"), &[]);
    assert_eq!((current.as_str(), note.as_str()), ("Gone", "Gone is missing: weighed as Default, 1.29 g/cm³"));
    ok(&mut h);
    assert_eq!(h.app.session.doc.feature(id).unwrap().material, Some(FeatureMaterial::Named("Gone".into())));
}

/// Looking through library grades copies none; OK copies the one chosen, and one Undo takes back
/// the edit and the copy.
#[test]
fn only_ok_copies_a_library_material_and_one_undo_takes_it_back() {
    let mut h = design(json!("Grade A"));
    let count = h.app.session.doc.user_materials.len();
    edit(&mut h, "F1");
    choose(&mut h, Choice::Entry(ENTRY.into()));
    assert_eq!(sent(&h)["entry"], ENTRY);
    let previewed = preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(!json!(previewed).to_string().contains("s355j2"), "{previewed:?}");
    assert_eq!(h.app.session.doc.user_materials.len(), count);
    ok(&mut h);
    assert_eq!((material(&h, "T1").as_str(), h.app.session.doc.user_materials.len()), ("S355J2", count + 1));
    assert_eq!(h.app.preferences.library_recent.front().map(String::as_str), Some(ENTRY), "used lately");
    run(&mut h, "edit.undo", json!({}));
    assert_eq!((material(&h, "T1").as_str(), h.app.session.doc.user_materials.len()), ("Grade A", count));
}

#[test]
fn tubes_with_their_own_material_are_counted_and_put_back_in_one_undo_step() {
    let mut h = design(json!("Grade A"));
    edit(&mut h, "F1");
    let own_of = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Frame(m) => m.own_material.clone(),
        k => panic!("{k:?}"),
    };
    assert!(own_of(&h).is_empty());
    h.call("ui.key", json!({"key": "Escape"}));
    h.frames_after_preview(10);
    assert!(h.app.dialog.is_none());
    run(&mut h, "material.assign", json!({"bodies": ["T1"], "material": "Grade B"}));
    edit(&mut h, "F1");
    assert_eq!(own_of(&h), ["T1"]);
    let Kind::Frame(m) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
    m.put_back = true;
    h.frames_after_preview(30);
    ok(&mut h);
    assert_eq!(material(&h, "T1"), "Grade A");
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(material(&h, "T1"), "Grade B");
}

#[test]
fn a_connector_starts_with_its_members_materials_and_says_what_they_are() {
    let mut h = design(json!("Grade A"));
    post(&mut h, 2, json!("Grade A"));
    post(&mut h, 3, json!("Grade B"));
    connector(&mut h, &[1, 2, 3]);
    assert_eq!(setting(h.app.dialog.as_mut().unwrap()).choice, Choice::Member);
    assert!(sent(&h).get("material").is_none());
    let bodies = ["T1", "T2", "T3"].map(String::from);
    let (current, note) = shown(&h.app.session, &Choice::Member, &bodies);
    assert_eq!((current.as_str(), note.as_str()), ("Same as member", "Grade A on 2, Grade B on 1"));
    assert_eq!(shown(&h.app.session, &Choice::Member, &bodies[..1]).1, "Grade A, 7.80 g/cm³");
    choose(&mut h, Choice::NotSet);
    assert_eq!(sent(&h).get("material"), Some(&Value::Null));
    ok(&mut h);
    let f = h.app.session.doc.features.last().unwrap();
    assert_eq!(f.material, None);
    // As one from an older design: Not set, until it is changed.
    let name = f.name.clone();
    edit(&mut h, &name);
    assert_eq!(setting(h.app.dialog.as_mut().unwrap()).choice, Choice::NotSet);
    assert!(sent(&h).get("material").is_none());
    choose(&mut h, Choice::Member);
    assert_eq!(sent(&h)["material"], "member");
    ok(&mut h);
    let plates: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| !n.starts_with('T')).collect();
    assert_eq!(plates.iter().map(|b| material(&h, b)).collect::<Vec<_>>(), ["Grade A", "Grade A", "Grade B"], "{plates:?}");
}

/// Physical Material on a tube shows that it follows its frame, leaves it so on OK, and puts back
/// one given its own.
#[test]
fn physical_material_puts_a_tube_back_to_its_frames() {
    let mut h = design(json!("Grade A"));
    let start = |h: &mut Harness| {
        run(h, "select.set", json!({"items": [{"type": "body", "name": "T1"}]}));
        h.call("ui.start", json!({"command": "material.assign"}));
        h.frames(3);
    };
    let bodies = ["T1".to_string()];
    assert_eq!(follow_row(&h.app.session.doc, &bodies), Some(("From the frame (Grade A)".into(), true)));
    start(&mut h);
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1, json!({"bodies": ["T1"], "follow": true}));
    h.app.dialog = None;
    run(&mut h, "material.assign", json!({"bodies": ["T1"], "material": "Grade B"}));
    assert_eq!(follow_row(&h.app.session.doc, &bodies), Some(("From the frame (Grade A)".into(), false)));
    start(&mut h);
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["material"], "Grade B");
    let at = |name: &str| solidcraft_ui_registry::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
    let p = at("dialog:Material");
    click(&mut h, p);
    h.frames(3);
    let p = at("dialog:Material follow");
    click(&mut h, p);
    h.frames(3);
    ok(&mut h);
    assert_eq!(h.app.session.doc.material_source("T1").map(|s| s != MaterialSource::Own), Some(true));
    assert_eq!(material(&h, "T1"), "Grade A");
    // Nothing to follow: no such row.
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Box"}));
    let block = h.app.session.model.state().bodies.last().unwrap().name.clone();
    assert_eq!(follow_row(&h.app.session.doc, &["T1".into(), block]), None);
}

/// The row as the user works it: open the list, type, pick.
#[test]
fn a_material_is_searched_for_and_picked_in_the_frame_dialog() {
    let mut h = design(json!("Grade A"));
    let id = feature(&h.app, "F1");
    assert!(for_feature(&h.app, id, None).is_some());
    edit(&mut h, "F1");
    let at = |name: &str| solidcraft_ui_registry::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
    click(&mut h, at("dialog:Material"));
    h.frames(4);
    h.call("ui.text", json!({"text": "s355j2"}));
    h.frames(4);
    click(&mut h, at(&format!("dialog:frame_material:entry:{ENTRY}")));
    h.frames(4);
    assert_eq!(setting(h.app.dialog.as_mut().unwrap()).choice, Choice::Entry(ENTRY.into()));
}

/// Two tubes with their own material, one of which the edit takes away.
#[test]
fn a_tube_the_edit_takes_away_does_not_stop_the_others_being_put_back() {
    let mut h = Harness::new();
    run(&mut h, "material.create", json!({"name": "Grade A", "density_g_cm3": 7.8}));
    run(&mut h, "material.create", json!({"name": "Grade B", "density_g_cm3": 7.7}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [300, 0]]}));
    run(&mut h, "sketch.line", json!({"points": [[0, 200], [300, 200]]}));
    run(&mut h, "sketch.finish", json!({}));
    let profile = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    run(&mut h, "frame.member", json!({"sketch": "P", "name": "F", "profile": profile, "material": "Grade A"}));
    let tubes: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(tubes.len(), 2);
    run(&mut h, "material.assign", json!({"bodies": tubes, "material": "Grade B"}));
    edit(&mut h, "F");
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Frame(m) = &mut d.kind else { panic!() };
    assert_eq!(m.own_material.len(), 2);
    m.put_back = true;
    m.all = false;
    let lines = d.inputs.iter_mut().find(|i| i.items.len() == 2).expect("the two lines");
    lines.items.truncate(1);
    h.frames_after_preview(30);
    ok(&mut h);
    let left: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(material(&h, &left[0]), "Grade A");
    run(&mut h, "edit.undo", json!({}));
    assert!(tubes.iter().all(|t| material(&h, t) == "Grade B"));
}

/// Remember dialog values keeps a frame's options, not its material: that is the last frame's in
/// this design, and a name from another design would be refused.
#[test]
fn a_remembered_frame_dialog_starts_with_the_designs_last_material() {
    let mut h = design(json!("Grade A"));
    h.app.preferences.remember_dialog_values = true;
    let mut last = Dialog::for_command(&h.app, "frame.member").unwrap();
    setting(&mut last).choice = named("Of another design");
    crate::dialogs::remember(&mut h.app, &last);
    let mut next = Dialog::for_command(&h.app, "frame.member").unwrap();
    assert_eq!(setting(&mut next).choice, named("Grade A"));
}

fn physical_material(h: &mut Harness, body: &str) {
    run(h, "select.set", json!({"items": [{"type": "body", "name": body}]}));
    h.call("ui.start", json!({"command": "material.assign"}));
    h.frames(3);
}

fn press(h: &mut Harness, name: &str) {
    let at = solidcraft_ui_registry::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
    click(h, at);
    h.frames(3);
}

/// Editing the material a tube has from its frame changes that material, not where it comes from.
#[test]
fn editing_the_frames_material_leaves_the_tube_following_it() {
    let mut h = design(json!("Grade A"));
    physical_material(&mut h, "T1");
    press(&mut h, "material:edit");
    let mut d = h.app.dialog.take().unwrap();
    let Kind::Material { index, editor } = &mut d.kind else { panic!() };
    assert!(editor.editing());
    editor.save(&mut h.app, index).unwrap();
    h.app.dialog = Some(d);
    h.frames(3);
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["follow"], true);
}

/// *From the frame* chosen, then a body with nothing to follow picked instead: its material can be
/// duplicated as usual.
#[test]
fn a_body_with_nothing_to_follow_has_its_material_buttons_back() {
    let mut h = design(json!("Grade A"));
    run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Box"}));
    let block = h.app.session.model.state().bodies.last().unwrap().name.clone();
    physical_material(&mut h, "T1");
    press(&mut h, "dialog:Material");
    press(&mut h, "dialog:Material follow");
    let items = &mut h.app.dialog.as_mut().unwrap().inputs[0].items;
    *items = vec![Sel::Body { name: block }];
    h.frames(3);
    press(&mut h, "material:duplicate");
    let Kind::Material { editor, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!() };
    assert!(editor.editing());
}

/// A copy follows the tube it was copied from: when that has its own material, not the frame.
#[test]
fn a_copy_of_a_tube_with_its_own_material_is_from_the_original() {
    let mut h = design(json!("Grade A"));
    run(&mut h, "solid.move", json!({"bodies": ["T1"], "translate": [200, 0, 0], "copy": true}));
    let copy = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "T1").unwrap();
    let label = |h: &Harness| follow_row(&h.app.session.doc, std::slice::from_ref(&copy)).map(|r| r.0);
    assert_eq!(label(&h).as_deref(), Some("From the frame (Grade A)"));
    run(&mut h, "material.assign", json!({"bodies": ["T1"], "material": "Grade B"}));
    assert_eq!(label(&h).as_deref(), Some("From the original (Grade B)"));
}

/// An end picked on a second placement of a component names the placed body; its material is the
/// component's.
#[test]
fn an_end_on_a_second_placement_has_its_members_material() {
    let mut h = Harness::new();
    run(&mut h, "material.create", json!({"name": "Grade A", "density_g_cm3": 7.8}));
    let part = run(&mut h, "component.create", json!({"name": "Part"}));
    post(&mut h, 1, json!("Grade A"));
    run(&mut h, "occurrence.copy", json!({"component": part["component"], "translate": [500, 0, 0]}));
    let world = h.app.session.world_state().unwrap();
    let placed: Vec<String> = world.bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(placed.len(), 2, "{placed:?}");
    let picks: Vec<Sel> = placed.iter().map(|b| Sel::Face { body: b.clone(), index: 0, point: Default::default() }).collect();
    let note = shown(&h.app.session, &Choice::Member, &members(&h.app.session, &picks)).1;
    assert_eq!(note, "Grade A, 7.80 g/cm³", "{placed:?}");
}

/// A material may be called `Member`, the word the commands use for following the members.
#[test]
fn a_material_called_member_is_not_same_as_member() {
    let mut h = design(json!("Grade A"));
    run(&mut h, "material.create", json!({"name": "Member", "density_g_cm3": 2.0}));
    edit(&mut h, "F1");
    choose(&mut h, named("Member"));
    ok(&mut h);
    assert_eq!(material(&h, "T1"), "Member");
    connector(&mut h, &[1]);
    choose(&mut h, named("Member"));
    ok(&mut h);
    let made = h.app.session.doc.features.last().unwrap();
    assert_eq!(made.material, Some(FeatureMaterial::Named("Member".into())));
}

/// Two rows may show one name: opening the list and pressing Enter keeps the one chosen.
#[test]
fn enter_keeps_the_chosen_one_of_two_rows_of_one_name() {
    let mut h = design(json!("Grade A"));
    run(&mut h, "material.create", json!({"name": "Same as member", "density_g_cm3": 2.0}));
    connector(&mut h, &[1]);
    choose(&mut h, named("Same as member"));
    h.frames(2);
    click(&mut h, solidcraft_ui_registry::handle_at("dialog:Material").unwrap());
    h.frames(4);
    h.call("ui.key", json!({"key": "Enter"}));
    h.frames(4);
    assert!(h.app.dialog.is_some(), "Enter was the list's");
    assert_eq!(setting(h.app.dialog.as_mut().unwrap()).choice, named("Same as member"));
}

#[test]
fn a_new_frame_does_not_start_with_a_material_the_design_no_longer_has() {
    let mut h = design(json!("Grade A"));
    let id = feature(&h.app, "F1");
    h.app.session.doc_mut().feature_mut(id).unwrap().material = Some(FeatureMaterial::Named("Gone".into()));
    h.call("ui.start", json!({"command": "frame.member"}));
    assert_eq!(setting(h.app.dialog.as_mut().unwrap()).choice, Choice::NotSet);
}
