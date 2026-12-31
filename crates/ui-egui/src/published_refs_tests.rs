use serde_json::{Value, json};
use solidcraft_engine::Sel;

use crate::dialogs::Kind;
use crate::dialogs_assembly::Asm;
use crate::scenario::Harness;

fn run(h: &mut Harness, id: &str, p: Value) -> Value {
    h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A 40 x 40 plate `height` thick with a bore of radius 8 at (20, 20) that publishes its `Seat`,
/// a frame at the top of the bore.
fn bearing(h: &mut Harness, name: &str, parent: &Value, height: f64) -> (u64, u64) {
    let made = run(h, "component.create", json!({"name": name, "grounded": false, "parent": parent}));
    let (c, o) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let body = format!("{name}Body");
    run(h, "solid.box", json!({"length": 40, "width": 40, "height": height, "corner": [0, 0, 0], "operation": "new_body", "body_name": body}));
    run(h, "solid.cylinder", json!({"radius": 8, "height": 60, "base": [20, 20, -5], "axis": "Z", "operation": "cut", "targets": [body]}));
    let origin = json!({"occurrence": o, "circle": [20, 20, height], "x": [1, 0, 0]});
    run(h, "published.create", json!({"component": c, "name": "Seat", "origin": origin}));
    run(h, "component.activate", json!({"component": 0}));
    (c, o)
}

struct Machine {
    h: Harness,
    cartridge: u64,
    cartridge_at: u64,
    second: u64,
    spindle_at: u64,
}

fn machine() -> Machine {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    let made = run(&mut h, "component.create", json!({"name": "Cartridge", "grounded": true}));
    let (cartridge, cartridge_at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    run(&mut h, "component.activate", json!({"component": 0}));
    let (c, _) = bearing(&mut h, "Bearing", &json!(cartridge), 10.0);
    let second = run(&mut h, "occurrence.copy", json!({"component": c}))["occurrence"].as_u64().unwrap();
    run(&mut h, "occurrence.move", json!({"occurrence": second, "translate": [100, 0, 0], "capture": true}));
    run(&mut h, "published.create", json!({"component": cartridge, "name": "Output", "from": {"occurrence": second, "published": "Seat"}}));
    let made = run(&mut h, "component.create", json!({"name": "Spindle", "grounded": false}));
    run(&mut h, "solid.cylinder", json!({"radius": 5, "height": 30, "base": [0, 0, 0], "axis": "Z", "operation": "new_body", "body_name": "Shaft"}));
    run(&mut h, "component.activate", json!({"component": 0}));
    h.frames(3);
    Machine { h, cartridge, cartridge_at, second, spindle_at: made["occurrence"].as_u64().unwrap() }
}

#[track_caller]
fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    h.frames(3);
}

/// Opens the choice `row` and picks `option` in its list.
#[track_caller]
fn choose(h: &mut Harness, row: &str, option: &str) {
    click(h, &format!("dialog:{row}"));
    click(h, &format!("dialog:{row}:{option}"));
}

fn output(m: &Machine) -> u64 {
    m.h.app.session.doc.assembly.published.iter().find(|r| r.component == m.cartridge).unwrap().id
}

#[test]
fn the_joint_dialog_lists_published_items_only_and_lights_the_source_of_the_picked_one() {
    let mut m = machine();
    m.h.app.start("joint.create");
    m.h.frames(3);
    choose(&mut m.h, "Published reference", "Output (Cartridge:1) · Frame");
    let picked = Sel::Published { path: vec![m.cartridge_at], id: output(&m) };
    let dialog = m.h.app.dialog.as_ref().unwrap();
    assert_eq!(dialog.inputs[0].items, [picked]);
    assert_eq!(dialog.active, 1, "on to the other component");
    // The bore of the second bearing is lit, through the cartridge's placement.
    let bodies = m.h.app.session.occurrence_bodies(&[m.cartridge_at, m.second], false).unwrap();
    let lit = super::lit(&m.h.app);
    assert!(!lit.is_empty() && lit.iter().all(|s| matches!(s, Sel::Face { body, .. } if bodies.contains(body))), "{lit:?} not on {bodies:?}");
    assert_eq!(super::source_line(&m.h.app.session, &[m.cartridge_at], output(&m)).unwrap(), "Cartridge:1 / Bearing:2 / Seat");
    // The path stays in the dialog while the other side is picked.
    assert!(crate::scenario::handle_at("dialog:hint:published_source_0").is_some());
    // Both bearings' seats, and the cartridge's output: nothing else the parts have.
    assert_eq!(super::choices(&m.h.app.session).len(), 3);

    let st = m.h.app.session.world_state().unwrap();
    let shaft = st.bodies.iter().find(|b| b.name.contains("Shaft")).unwrap().name.clone();
    let end = json!({"type": "face", "body": shaft, "point": [1, 0, 0]});
    run(&mut m.h, "select.set", json!({ "items": [end] }));
    let face = m.h.app.session.selection[0].clone();
    m.h.app.dialog.as_mut().unwrap().inputs[1].items = vec![face];
    m.h.frames(3);
    click(&mut m.h, "dialog:ok");
    let joint = &m.h.app.session.doc.assembly.joints[0];
    assert_eq!((joint.a.occurrence, joint.a.published), (m.cartridge_at, Some(output(&m))));

    // Edit Joint opens on the reference, and OK without a change keeps it.
    let id = joint.id;
    let dialog = crate::dialogs_assembly::edit_joint(&m.h.app, id).unwrap();
    assert!(matches!(&dialog.kind, Kind::Assembly(Asm::Joint(f)) if matches!(f.sides[0], Some(Sel::Published { .. }))));
    m.h.app.dialog = Some(dialog);
    m.h.frames(3);
    click(&mut m.h, "dialog:ok");
    assert_eq!(m.h.app.session.doc.assembly.joints[0].a.published, Some(output(&m)));
}

#[test]
fn a_design_that_publishes_nothing_shows_no_row_for_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.start("joint.create");
    h.frames(3);
    assert!(crate::scenario::handle_at("dialog:Published reference").is_none());
}

#[test]
fn the_browser_menu_opens_the_list_where_a_reference_is_published_renamed_and_deleted() {
    let mut m = machine();
    let at = crate::scenario::handle_at("row:Spindle:1").expect("the Spindle's row");
    m.h.step(&json!({"click": [at.x, at.y], "button": "right"})).unwrap();
    m.h.frames(2);
    m.h.call("ui.menuPick", json!({"item": "ui.publishedRefs"}));
    m.h.frames(3);
    let spindle = m.h.app.session.occurrence_placement(&[m.spindle_at]).unwrap().component;
    let opened = m.h.app.published_refs.as_ref().expect("the window opens on the row's placement");
    assert_eq!((opened.component, opened.path.as_slice()), (spindle, &[m.spindle_at][..]));
    // Nothing selected: it says what to do.
    click(&mut m.h, "published:publish");
    assert!(m.h.app.published_refs.as_ref().unwrap().error.is_some());
    let st = m.h.app.session.world_state().unwrap();
    let shaft = st.bodies.iter().find(|b| b.name.contains("Shaft")).unwrap().name.clone();
    run(&mut m.h, "select.set", json!({"items": [{"type": "face", "body": shaft, "point": [1, 0, 0]}]}));
    choose(&mut m.h, "Kind", "Plane");
    m.h.app.published_refs.as_mut().unwrap().name = "End".into();
    m.h.frames(2);
    click(&mut m.h, "published:publish");
    let error = m.h.app.published_refs.as_ref().unwrap().error.clone();
    assert_eq!(error, None);
    let made = m.h.app.session.doc.assembly.published.last().unwrap().clone();
    assert_eq!((made.component, made.name.as_str()), (spindle, "End"));

    run(&mut m.h, "select.set", json!({"items": []}));
    let dark = crate::viewport::highlight_key(&m.h.app);
    choose(&mut m.h, "Published reference", "End · Plane");
    // The view lights the face it is on, with no dialog open and nothing selected.
    assert!(matches!(super::lit(&m.h.app)[..], [Sel::Face { .. }]));
    assert_ne!(crate::viewport::highlight_key(&m.h.app), dark);
    m.h.app.published_refs.as_mut().unwrap().name = "Tail".into();
    m.h.frames(2);
    click(&mut m.h, "published:rename");
    assert_eq!(m.h.app.session.doc.assembly.published_ref(made.id).unwrap().name, "Tail");
    choose(&mut m.h, "Published reference", "Tail · Plane");
    click(&mut m.h, "published:delete");
    assert!(m.h.app.session.doc.assembly.published_ref(made.id).is_err());
}

#[test]
fn a_reference_passed_on_has_the_kind_it_comes_with() {
    let mut m = machine();
    let (cartridge, at) = (m.cartridge, m.cartridge_at);
    super::open(&mut m.h.app, cartridge, vec![at]);
    m.h.frames(3);
    assert!(crate::scenario::handle_at("dialog:Kind").is_some());
    choose(&mut m.h, "From", "Seat (Bearing:1)");
    assert!(crate::scenario::handle_at("dialog:Kind").is_none());
    m.h.app.published_refs.as_mut().unwrap().name = "Input".into();
    m.h.frames(2);
    click(&mut m.h, "published:publish");
    let made = m.h.app.session.doc.assembly.published.last().unwrap();
    assert_eq!((made.component, made.name.as_str()), (cartridge, "Input"));
}

#[test]
fn replace_component_waits_for_a_choice_and_shows_what_moves() {
    let mut m = machine();
    let b = json!({"occurrence": m.spindle_at, "frame": {"origin": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}});
    let a = json!({"occurrence": m.cartridge_at, "published": "Output"});
    run(&mut m.h, "joint.create", json!({"name": "Spin", "type": "revolute", "a": a, "b": b, "flip": true}));
    let (heavy, _) = bearing(&mut m.h, "Heavy", &json!(0), 12.0);
    run(&mut m.h, "select.set", json!({"items": [{"type": "occurrence", "path": [m.cartridge_at, m.second]}]}));
    m.h.app.start("occurrence.replace");
    m.h.frames(3);
    choose(&mut m.h, "Replace with", "Heavy");
    let problems = |m: &Machine| {
        let w = m.h.app.replace_component.as_ref().unwrap();
        w.checked.as_ref().unwrap().2.as_ref().unwrap()["problems"].as_array().unwrap().len()
    };
    assert_eq!(problems(&m), 1, "the same name is not taken by itself");
    click(&mut m.h, "dialog:ok");
    assert!(m.h.app.replace_component.is_some(), "Replace is off until the reference in use has a replacement");
    choose(&mut m.h, "Seat · Frame", "Seat");
    assert_eq!(problems(&m), 0);
    click(&mut m.h, "dialog:ok");
    assert!(m.h.app.replace_component.is_none());
    let s = &m.h.app.session;
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == m.second).unwrap().component, heavy);
    let world = solidcraft_engine::doc::joints::occurrence_world(&s.doc, m.spindle_at);
    assert!((world[3][2] - 12.0).abs() < 1e-6, "{world:?}");
}

#[test]
fn replace_component_names_what_is_built_on_the_old_part_and_stays_off() {
    let mut m = machine();
    let made = run(&mut m.h, "component.create", json!({"name": "Old", "grounded": false}));
    let (old, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let sketch = run(&mut m.h, "sketch.create", json!({"plane": "XY"}))["sketch"].clone();
    run(&mut m.h, "sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [205, 5]}));
    run(&mut m.h, "sketch.finish", json!({}));
    run(&mut m.h, "component.activate", json!({"component": 0}));
    run(&mut m.h, "solid.extrude", json!({"sketch": sketch, "distance": 3, "operation": "new_body", "body_name": "Rib"}));
    bearing(&mut m.h, "Heavy", &json!(0), 12.0);
    run(&mut m.h, "select.set", json!({"items": [{"type": "occurrence", "path": [at]}]}));
    m.h.app.start("occurrence.replace");
    m.h.frames(3);
    choose(&mut m.h, "Replace with", "Heavy");
    let w = m.h.app.replace_component.as_ref().unwrap();
    let problems = w.checked.as_ref().unwrap().2.as_ref().unwrap()["problems"].clone();
    assert!(problems[0]["message"].as_str().unwrap().contains("Extrude1 is built on Old"), "{problems}");
    assert!(crate::scenario::handle_at("dialog:report:replace_problem_0").is_some());
    click(&mut m.h, "dialog:ok");
    assert!(m.h.app.replace_component.is_some(), "Replace is off");
    let doc = &m.h.app.session.doc;
    assert_eq!(doc.occurrences.iter().find(|o| o.id == at).unwrap().component, old);
}
