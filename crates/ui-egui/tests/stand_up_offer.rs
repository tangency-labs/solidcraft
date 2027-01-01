//! The "Stand this part up?" offer can be answered by handle (#1905): its buttons are published
//! as `stand_up:stand`, `stand_up:leave` and `stand_up:never`, it stays up through a camera move
//! and a command until answered, and `ui.prefs {"stand_up": false}` leaves the file as it is.
//! A file from a program not known to save Y up gets a small note instead by default (#7717),
//! with `stand_up:stand`, `stand_up:never` and its close (×), `toast:stand_up:close` (also published
//! as `stand_up:dismiss`, the Close button's handle, #7971); Preferences picks the dialog or nothing.
use serde_json::json;
use solidcraft_engine::geom::prelude::*;
use solidcraft_ui_egui::prefs::StandUpUnknown;
use solidcraft_ui_egui::scenario::Harness;

/// A harness with a 10 × 40 × 5 mm box (Y up) just opened from STEP, from a program not known to
/// save Y up, with Preferences set to ask in the dialog: the dialog is up.
fn opened() -> Harness {
    let h = opened_from("'Example CAD','Example CAD'", |h| h.app.preferences.stand_up_unknown = StandUpUnknown::Ask);
    assert_eq!(h.app.stand_up.as_ref().map(Vec::len), Some(1), "the file's body is offered");
    assert!(!h.app.stand_up_note, "in the dialog");
    h
}

/// The same box, its FILE_NAME naming `programs` (preprocessor, originating system), opened
/// after `prepare` has set the app up.
fn opened_from(programs: &str, prepare: impl FnOnce(&mut Harness)) -> Harness {
    opened_boxes([10.0, 40.0, 5.0], &[[0.0, 0.0, 0.0]], programs, prepare)
}

/// A 40 × 40 × 10 mm plate resting on its broad face: the right way up (Z up).
const UPRIGHT: [f64; 3] = [40.0, 40.0, 10.0];
/// The same plate as a Y-up program saves it: resting on its broad face across Y, so here it
/// stands on its edge, 40 mm tall (lying on its back); stood up it is 10 mm tall.
const ON_ITS_BACK: [f64; 3] = [40.0, 10.0, 40.0];

/// One box of `size` (X, Y, Z), exported with FILE_NAME naming `programs`, opened after
/// `prepare`.
fn opened_box(size: [f64; 3], programs: &str, prepare: impl FnOnce(&mut Harness)) -> Harness {
    opened_boxes(size, &[[0.0, 0.0, 0.0]], programs, prepare)
}

/// Export `corners` boxes of `size` (X, Y, Z) to STEP using a lightweight `Session` (no UI
/// `Harness`) and cache the STEP text per geometry key within the process.
fn step_template(size: [f64; 3], corners: &[[f64; 3]]) -> String {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    type Key = ([u64; 3], Vec<[u64; 3]>);
    static CACHE: OnceLock<Mutex<HashMap<Key, String>>> = OnceLock::new();
    let key: Key = (size.map(f64::to_bits), corners.iter().map(|c| c.map(f64::to_bits)).collect());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(text) = cache.lock().unwrap().get(&key) {
        return text.clone();
    }
    let mut s = solidcraft_engine::Session::default();
    for corner in corners {
        let [length, width, height] = size;
        s.execute("solid.box", &json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new_body"})).unwrap();
    }
    static EXPORT_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp = std::env::temp_dir().join(format!(
        "solidcraft-standup-tmpl-{}-{}.step",
        std::process::id(),
        EXPORT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let path_str = tmp.to_string_lossy().into_owned();
    s.execute("file.export", &json!({"path": path_str})).unwrap();
    let text = std::fs::read_to_string(&tmp).unwrap();
    let _ = std::fs::remove_file(&tmp);
    cache.lock().unwrap().entry(key).or_insert_with(|| text.clone());
    text
}

/// Boxes of `size` (X, Y, Z) with their corners at `corners`, each its own body, exported to STEP
/// with FILE_NAME naming `programs`, opened after `prepare` has set the app up.
fn opened_boxes(size: [f64; 3], corners: &[[f64; 3]], programs: &str, prepare: impl FnOnce(&mut Harness)) -> Harness {
    let text = step_template(size, corners);
    let mut h = Harness::new();
    let path = h.dir.join("tall_in_y.step").to_string_lossy().into_owned();
    // Another program's file: SolidCraft's own exports already have Z up (#5150).
    std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", programs)).unwrap();
    prepare(&mut h);
    h.app.open_path_async(&path);
    // The file's import options come first, and leave the up axis to the offer (`import_options`).
    h.frames(2);
    assert!(h.app.import_options.is_some(), "a STEP file opened from the window asks its options");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    h
}

fn height(h: &Harness) -> f64 {
    let b = solidcraft_engine::view::bounds(&h.app.session).unwrap();
    b.max.z - b.min.z
}

#[test]
fn the_offer_buttons_are_handles() {
    let mut h = opened();
    for name in ["stand_up:stand", "stand_up:leave", "stand_up:never"] {
        assert!(h.at(&json!({"handle": name})).is_ok(), "{name} is published");
    }
    // Unanswered, it stays up through a camera move and a command.
    h.run(&json!([{"camera": {"yaw": 0.6, "pitch": 0.4}}, {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}}]))
        .unwrap();
    h.frames(3);
    assert!(h.app.stand_up.is_some(), "the offer waits for an answer");
    h.run(&json!([{"click": {"handle": "stand_up:stand"}}])).unwrap();
    h.frames(3);
    assert!(h.app.stand_up.is_none());
    assert!((height(&h) - 40.0).abs() < 1e-6, "stood up: {}", height(&h));
}

#[test]
fn leave_it_keeps_the_file_and_the_preference() {
    let mut h = opened();
    h.run(&json!([{"click": {"handle": "stand_up:leave"}}])).unwrap();
    h.frames(3);
    assert!(h.app.stand_up.is_none());
    assert!(h.app.preferences.offer_stand_up);
    assert!((height(&h) - 5.0).abs() < 1e-6);
    assert!(h.at(&json!({"handle": "stand_up:leave"})).is_err(), "the offer is gone");
}

#[test]
fn dont_ask_again_turns_the_offer_off() {
    let mut h = opened();
    h.run(&json!([{"click": {"handle": "stand_up:never"}}])).unwrap();
    h.frames(3);
    assert!(h.app.stand_up.is_none());
    assert!(!h.app.preferences.offer_stand_up);
    assert!((height(&h) - 5.0).abs() < 1e-6);
}

#[test]
fn prefs_stand_up_false_leaves_the_offer() {
    let mut h = opened();
    let r = h.call("ui.prefs", json!({"stand_up": false}));
    assert_eq!(r["result"]["stand_up_offer"], json!(null), "{r}");
    assert_eq!(r["result"]["offer_stand_up"], json!(true), "{r}");
    assert!((height(&h) - 5.0).abs() < 1e-6);
}

#[test]
fn a_solidworks_header_shows_the_offer_and_does_not_turn_the_file() {
    crate::support::run_parallel(&[0usize, 1], |&case| match case {
        0 => {
            let h = opened_box(ON_ITS_BACK, "'SolidWorks 2021','SolidWorks 2021'", |_| {});
            assert_eq!(h.app.stand_up.as_ref().map(Vec::len), Some(1), "offered");
            assert!(h.app.stand_up_reason, "with the reason line");
            assert!(!h.app.stand_up_note, "in the dialog");
            assert!(!h.app.status_undo, "nothing was turned");
            assert!((height(&h) - 40.0).abs() < 1e-6, "not turned: {}", height(&h));
        }
        _ => {
            // An unknown exporter gets the offer without the reason.
            assert!(!opened().app.stand_up_reason);
        }
    });
}

#[test]
fn stand_it_up_from_a_solidworks_offer_turns_once_and_undo_restores() {
    let mut h = opened_box(ON_ITS_BACK, "'SolidWorks 2021','SolidWorks 2021'", |_| {});
    h.run(&json!([{"click": {"handle": "stand_up:stand"}}])).unwrap();
    h.frames(3);
    assert!((height(&h) - 10.0).abs() < 1e-6, "stood up: {}", height(&h));
    assert!(!h.app.stand_up_reason);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((height(&h) - 40.0).abs() < 1e-6, "undone: {}", height(&h));
}

#[test]
fn a_solidcraft_header_is_left_alone() {
    let h = opened_from("'SolidCraft','SolidCraft'", |_| {});
    assert!(h.app.stand_up.is_none(), "no offer");
    assert!(!h.app.status_undo);
    assert!((height(&h) - 5.0).abs() < 1e-6, "not turned: {}", height(&h));
}

#[test]
fn the_offer_preference_off_stops_every_offer() {
    let off = |h: &mut Harness| h.app.preferences.offer_stand_up = false;
    crate::support::run_parallel(&[0usize, 1], |&case| match case {
        0 => assert!(opened_from("'Example CAD','Example CAD'", off).app.stand_up.is_none()),
        _ => {
            let h = opened_from("'SolidWorks 2021','SolidWorks 2021'", off);
            assert!(h.app.stand_up.is_none());
            assert!((height(&h) - 5.0).abs() < 1e-6, "not turned: {}", height(&h));
        }
    });
}

#[test]
fn turn_up_axis_in_the_component_menu_turns_and_undo_restores() {
    // Leave the offer, then fix the orientation from the right-click menu.
    let mut h = opened();
    h.run(&json!([{"click": {"handle": "stand_up:leave"}}])).unwrap();
    h.frames(3);
    let occurrence = h.app.session.doc.occurrences.iter().map(|o| o.id).max().expect("the import's occurrence");
    h.app.run("occurrence.ground", json!({"occurrence": occurrence, "grounded": false})).unwrap();
    let items = solidcraft_ui_egui::context_menu::items(&h.app, &solidcraft_ui_egui::context_menu::Target::Occurrence { path: vec![occurrence] });
    let placement = items.iter().find(|i| i.label == "Placement").expect("the Placement flyout is in the menu");
    let turn = placement.children.iter().find(|i| i.id == "ui.turnUpAxis").expect("Turn Up Axis is in the Placement flyout");
    let labels: Vec<_> = turn.children.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, ["Y up \u{2192} Z up", "Z up \u{2192} Y up"]);
    let at = egui::pos2(10.0, 10.0);
    solidcraft_ui_egui::context_menu::run_item(&mut h.app, &turn.children[0], at);
    assert!((height(&h) - 40.0).abs() < 1e-6, "Y up to Z up: {}", height(&h));
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((height(&h) - 5.0).abs() < 1e-6, "undone: {}", height(&h));
    solidcraft_ui_egui::context_menu::run_item(&mut h.app, &turn.children[1], at);
    assert!((height(&h) - 40.0).abs() < 1e-6, "Z up to Y up: {}", height(&h));
}

#[test]
fn old_preferences_files_still_load() {
    // A file saved while "Stand up automatically" existed: the retired key is ignored.
    let old: solidcraft_ui_egui::prefs::Prefs = serde_json::from_str(r#"{"offer_stand_up": false, "auto_stand_up": true, "up_axis": "z"}"#).unwrap();
    assert!(!old.offer_stand_up, "the saved choice is kept");
    let empty: solidcraft_ui_egui::prefs::Prefs = serde_json::from_str("{}").unwrap();
    assert!(empty.offer_stand_up);
}

type V3 = cad_values::Vec3;

/// A stood-up SolidWorks file (its component still the active one), a sketch started by
/// `start`, a rectangle far from the part at x 200..220, y 0..10 on it, extruded 15 mm: the
/// sketch's world normal, the direction the view turned to look from, and the new body's bounds.
fn sketched_and_extruded(start: impl FnOnce(&mut Harness)) -> (V3, V3, solidcraft_engine::geom::Aabb3) {
    let mut h = opened_from("'SolidWorks 2021','SolidWorks 2021'", |h| h.app.preferences.navigation.look_at_anim = false);
    // Stand it up through the offer when one is waiting (a SolidWorks file is offered, not turned silently).
    if h.app.stand_up.is_some() {
        solidcraft_ui_egui::stand_up::stand_up(&mut h.app).unwrap();
        h.frames(2);
    }
    assert!((height(&h) - 40.0).abs() < 1e-6, "stood up: {}", height(&h));
    assert_ne!(h.app.session.active_component, 0, "the import's component is the one worked in");
    let before: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    start(&mut h);
    h.frames(2);
    let sketch = h.app.session.active_sketch.expect("a sketch is open");
    let normal = h.app.session.world_state().unwrap().sketch(sketch).unwrap().plane.normal();
    let back = h.app.cam.back();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [220, 10]})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 15})).unwrap();
    let world = h.app.session.world_state().unwrap();
    let made: Vec<_> = world.bodies.iter().filter(|b| !before.contains(&b.name)).collect();
    assert_eq!(made.len(), 1);
    (normal, back, made[0].mesh().bounds())
}

fn near(a: V3, b: [f64; 3]) -> bool {
    a.dist(V3::new(b[0], b[1], b[2])) < 1e-6
}

#[test]
fn a_sketch_on_the_xy_plane_shown_after_standing_up_extrudes_up() {
    // The origin planes the viewport and browser show are the design's: the XY picked there
    // stays flat, the view looks down on it and the extrude goes up, though the stood-up
    // component's own XY is now upright.
    let (normal, back, b) = sketched_and_extruded(|h| {
        solidcraft_ui_egui::dialogs::start_sketch(&mut h.app, &solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }).unwrap();
    });
    assert!(near(normal, [0.0, 0.0, 1.0]), "faces up: {normal:?}");
    assert!((back.z - 1.0).abs() < 1e-3, "looks down on it: {back:?}");
    assert!(near(b.min, [200.0, 0.0, 0.0]) && near(b.max, [220.0, 10.0, 15.0]), "{b:?}");
}

#[test]
fn a_sketch_on_the_stood_up_components_own_xy_is_turned_once() {
    // By name, a command's XY is the active component's own: upright now, facing -Y. The
    // sketch, the view and the extrude all follow it, the stand-up applied once.
    let (normal, back, b) = sketched_and_extruded(|h| {
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        solidcraft_ui_egui::dialogs::look_at_sketch(&mut h.app);
    });
    assert!(near(normal, [0.0, -1.0, 0.0]), "faces -Y: {normal:?}");
    assert!((back.y + 1.0).abs() < 1e-3, "looks at it from -Y: {back:?}");
    assert!(near(b.min, [200.0, -15.0, 0.0]) && near(b.max, [220.0, 0.0, 10.0]), "{b:?}");
}

/// Whether `text` was painted in the last frame (the note is painted, not a widget).
fn painted(h: &Harness, text: &str) -> bool {
    fn has(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(t) => t.galley.job.text == text,
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| has(s, text)),
            _ => false,
        }
    }
    h.shapes.iter().any(|c| has(&c.shape, text))
}

const UNKNOWN: &str = "'Example CAD','Example CAD'";
const SOLIDWORKS: &str = "'SolidWorks 2021','SolidWorks 2021'";

#[test]
fn an_unknown_exporter_lying_on_its_back_gets_the_note_not_the_dialog() {
    let mut h = opened_box(ON_ITS_BACK, UNKNOWN, |_| {});
    assert_eq!(h.app.stand_up.as_ref().map(Vec::len), Some(1), "offered");
    assert!(h.app.stand_up_note, "as the note");
    assert!(painted(&h, "Did this part open the wrong way up?"));
    assert!(h.widget("Stand this part up?").is_none(), "no dialog");
    for name in ["stand_up:stand", "stand_up:never", "toast:stand_up:close", "stand_up:dismiss"] {
        assert!(h.at(&json!({"handle": name})).is_ok(), "{name} is published");
    }
    // No Close button (#7971): the only control named Close is the note's ×, which the old handle finds.
    // All three from the frame last drawn: `h.at` runs frames after it reads, and the note can still
    // move then. It is placed clear of the operations panel, whose rows fade out once the file's
    // background work ends, on a frame that differs from run to run.
    let handle = |name: &str| solidcraft_ui_egui::scenario::handle_at(name).map(|p| [f64::from(p.x), f64::from(p.y)]);
    let close = handle("toast:stand_up:close").unwrap();
    let near = |p: [f64; 2]| (p[0] - close[0]).abs() < 1.0 && (p[1] - close[1]).abs() < 1.0;
    assert!(h.widget("Close").is_some_and(near), "the × is the Close: {:?} at {close:?}", h.widget("Close"));
    assert!(handle("stand_up:dismiss").is_some_and(near));
    assert!(h.at(&json!({"handle": "stand_up:leave"})).is_err(), "the dialog's buttons are not");
    // It doesn't hold anything up: the view and commands work while it shows.
    h.run(&json!([{"camera": {"yaw": 0.6, "pitch": 0.4}}, {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1, "corner": [100, 0, 0]}}}]))
        .unwrap();
    h.frames(3);
    assert!(h.app.stand_up.is_some(), "still offered");
    assert!((height(&h) - 40.0).abs() < 1e-6, "not turned: {}", height(&h));
    let r = h.call("ui.prefs", json!({}));
    assert_eq!(r["result"]["stand_up_note"], json!(true), "{r}");
    assert_eq!(r["result"]["stand_up_unknown"], json!("note"), "{r}");
}

#[test]
fn an_upright_file_from_an_unknown_exporter_gets_nothing() {
    crate::support::run_parallel(&[0usize, 1, 2], |&case| match case {
        0 => {
            let h = opened_box(UPRIGHT, UNKNOWN, |_| {});
            assert!(h.app.stand_up.is_none(), "a plate on its face: no offer");
            assert!(!painted(&h, "Did this part open the wrong way up?"), "a plate on its face");
        }
        1 => {
            let h = opened_box([10.0, 40.0, 5.0], UNKNOWN, |_| {});
            assert!(h.app.stand_up.is_none(), "a slab on its face: no offer");
            assert!(!painted(&h, "Did this part open the wrong way up?"), "a slab on its face");
        }
        _ => {
            // Nor an upright assembly of them.
            let h = opened_boxes(UPRIGHT, &[[0.0, 0.0, 0.0], [60.0, 0.0, 0.0]], UNKNOWN, |_| {});
            assert!(h.app.stand_up.is_none(), "upright assembly: no offer");
        }
    });
}

#[test]
fn an_unclear_file_from_an_unknown_exporter_still_gets_the_note() {
    // A cube says nothing about which way is up; a Y-up file is never left without an offer.
    let h = opened_box([40.0, 40.0, 40.0], UNKNOWN, |_| {});
    assert!(h.app.stand_up.is_some() && h.app.stand_up_note, "a cube gets the note");
}

#[test]
fn which_way_is_up_weighs_flat_area_then_the_box() {
    use solidcraft_ui_egui::stand_up::{Upright, upright};
    assert_eq!(upright(1600.0, 400.0, [40.0, 10.0, 40.0]), Upright::Z, "a broad base facing down Z");
    assert_eq!(upright(400.0, 1600.0, [40.0, 40.0, 10.0]), Upright::Y, "broad faces across Y");
    // Close areas: the box decides; the thin axis is up.
    assert_eq!(upright(100.0, 120.0, [40.0, 5.0, 40.0]), Upright::Y);
    assert_eq!(upright(120.0, 100.0, [40.0, 40.0, 5.0]), Upright::Z);
    assert_eq!(upright(100.0, 120.0, [40.0, 40.0, 40.0]), Upright::Unclear, "a cube says nothing");
    assert_eq!(upright(0.0, 0.0, [f64::NAN, 1.0, 1.0]), Upright::Unclear);
    assert_eq!(upright(f64::INFINITY, 1.0, [1.0, 1.0, 1.0]), Upright::Unclear);
}

fn click_note(h: &mut Harness, name: &str) {
    let [x, y] = h.at(&json!({"handle": name})).unwrap();
    h.call("ui.move", json!({"x": x, "y": y}));
    // Refresh the notice position after hover lays out the viewport again.
    let p = solidcraft_ui_egui::scenario::handle_at(name).unwrap();
    h.call("ui.click", json!({"x": p.x, "y": p.y}));
}

#[test]
fn the_notes_stand_it_up_turns_once_and_undo_restores() {
    let mut h = opened_box(ON_ITS_BACK, UNKNOWN, |_| {});
    click_note(&mut h, "stand_up:stand");
    h.frames(3);
    assert!(h.app.stand_up.is_none() && !h.app.stand_up_note, "the note is gone");
    assert!(!painted(&h, "Did this part open the wrong way up?"));
    assert!((height(&h) - 10.0).abs() < 1e-6, "stood up: {}", height(&h));
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((height(&h) - 40.0).abs() < 1e-6, "one undo step: {}", height(&h));
}

#[test]
fn the_notes_dont_ask_again_turns_the_offer_off() {
    let mut h = opened_box(ON_ITS_BACK, UNKNOWN, |_| {});
    click_note(&mut h, "stand_up:never");
    h.frames(3);
    assert!(h.app.stand_up.is_none(), "closed");
    assert!(!h.app.preferences.offer_stand_up, "the offer is off, as the dialog's Don't ask again");
    assert!((height(&h) - 40.0).abs() < 1e-6, "not turned: {}", height(&h));
}

#[test]
fn the_note_closes_on_dismiss_and_by_itself() {
    crate::support::run_parallel(&[0usize, 1], |&case| match case {
        0 => {
            let mut h = opened_box(ON_ITS_BACK, UNKNOWN, |_| {});
            click_note(&mut h, "toast:stand_up:close");
            h.frames(3);
            assert!(h.app.stand_up.is_none(), "dismissed");
            assert!(h.app.preferences.offer_stand_up, "the preference stays");
            assert!((height(&h) - 40.0).abs() < 1e-6, "not turned: {}", height(&h));
            assert!(h.at(&json!({"handle": "stand_up:stand"})).is_err(), "the note is gone");
        }
        _ => {
            let mut h = opened_box(ON_ITS_BACK, UNKNOWN, |_| {});
            let since = h.app.stand_up_note_since.expect("the note's clock started when it was drawn");
            h.frames(30);
            assert!(h.app.stand_up.is_some(), "half a second on, still up");
            // As if it had been up for the whole time without the pointer on it.
            h.app.stand_up_note_since = Some(since - solidcraft_ui_egui::stand_up::NOTE_SECONDS);
            h.frames(2);
            assert!(h.app.stand_up.is_none(), "gone by itself");
            assert!(!painted(&h, "Did this part open the wrong way up?"));
            assert!((height(&h) - 40.0).abs() < 1e-6, "not turned: {}", height(&h));
        }
    });
}

#[test]
fn the_unknown_programs_preference_picks_the_dialog_or_nothing() {
    crate::support::run_parallel(&[0usize, 1, 2, 3, 4], |&case| match case {
        0 => {
            // Ask: the dialog, as before, whichever way the file rests.
            let mut h = opened();
            assert!(h.widget("Stand this part up?").is_some(), "the dialog");
            assert!(!painted(&h, "Did this part open the wrong way up?"), "no note");
            assert!(h.at(&json!({"handle": "stand_up:dismiss"})).is_err());
        }
        1 => {
            let ask = |h: &mut Harness| h.app.preferences.stand_up_unknown = StandUpUnknown::Ask;
            assert!(opened_box(UPRIGHT, UNKNOWN, ask).app.stand_up.is_some(), "asked about an upright file too");
        }
        2 => {
            // Don't offer: nothing, and a SolidWorks file still gets the dialog.
            let off = |h: &mut Harness| h.app.preferences.stand_up_unknown = StandUpUnknown::Off;
            assert!(opened_box(ON_ITS_BACK, UNKNOWN, off).app.stand_up.is_none());
        }
        3 => {
            let off = |h: &mut Harness| h.app.preferences.stand_up_unknown = StandUpUnknown::Off;
            let h = opened_box(ON_ITS_BACK, SOLIDWORKS, off);
            assert!(h.app.stand_up.is_some() && !h.app.stand_up_note && h.app.stand_up_reason);
        }
        _ => {
            // Set through the control channel; a choice it doesn't know is refused.
            let mut h = Harness::new();
            let r = h.call("ui.prefs", json!({"stand_up_unknown": "ask"}));
            assert_eq!(r["result"]["stand_up_unknown"], json!("ask"), "{r}");
            assert_eq!(h.app.preferences.stand_up_unknown, StandUpUnknown::Ask);
            let r = h.call("ui.prefs", json!({"stand_up_unknown": "sometimes"}));
            assert_eq!(r["ok"], json!(false), "refused: {r}");
            assert_eq!(h.app.preferences.stand_up_unknown, StandUpUnknown::Ask);
            // The default is the note, and preferences saved before the choice existed read as it.
            let old: solidcraft_ui_egui::prefs::Prefs = serde_json::from_str(r#"{"offer_stand_up": true}"#).unwrap();
            assert_eq!(old.stand_up_unknown, StandUpUnknown::Note);
        }
    });
}

#[test]
fn a_solidworks_file_gets_the_dialog_or_the_note_when_upright() {
    crate::support::run_parallel(&[0usize, 1, 2], |&case| match case {
        0 => {
            // Lying on its back: the dialog.
            let mut h = opened_box(ON_ITS_BACK, SOLIDWORKS, |_| {});
            assert!(!h.app.stand_up_note, "not the note");
            assert!(h.widget("Stand this part up?").is_some(), "the dialog");
            assert!(!painted(&h, "Did this part open the wrong way up?"));
            for name in ["stand_up:stand", "stand_up:leave", "stand_up:never"] {
                assert!(h.at(&json!({"handle": name})).is_ok(), "{name} is published");
            }
        }
        1 => {
            // Already upright (saved Z up): only the note.
            let h = opened_box(UPRIGHT, SOLIDWORKS, |_| {});
            assert!(h.app.stand_up.is_some() && h.app.stand_up_note, "the note");
            assert!(h.widget("Stand this part up?").is_none(), "no dialog");
            assert!(painted(&h, "Did this part open the wrong way up?"));
        }
        _ => {
            // Ask in a dialog keeps the behaviour from before: the dialog, without looking.
            let h = opened_box(UPRIGHT, SOLIDWORKS, |h| h.app.preferences.stand_up_unknown = StandUpUnknown::Ask);
            assert!(h.app.stand_up.is_some() && !h.app.stand_up_note, "the dialog");
        }
    });
}

#[test]
fn a_file_with_several_bodies_is_an_assembly() {
    let two = [[0.0, 0.0, 0.0], [60.0, 0.0, 0.0]];
    crate::support::run_parallel(&[0usize, 1, 2], |&case| match case {
        0 => {
            let h = opened_boxes(ON_ITS_BACK, &two, UNKNOWN, |_| {});
            assert_eq!(h.app.stand_up.as_ref().map(Vec::len), Some(2));
            assert!(h.app.stand_up_assembly);
            assert!(painted(&h, "Did this assembly open the wrong way up?"), "the note says assembly");
        }
        1 => {
            let h = opened_boxes(ON_ITS_BACK, &two, SOLIDWORKS, |_| {});
            assert!(h.widget("Stand this assembly up?").is_some(), "the dialog says assembly");
            assert!(h.widget("Stand this part up?").is_none());
        }
        _ => {
            // One body is a part.
            assert!(!opened_box(ON_ITS_BACK, UNKNOWN, |_| {}).app.stand_up_assembly);
        }
    });
}

/// Two SolidWorks plates lying on their backs, 40 and 60 mm tall, opened one after the other in one
/// window without an answer to either offer: the first in tab 0, the second, shown, in tab 1.
fn two_plates_opened(prepare: impl FnOnce(&mut Harness)) -> Harness {
    let mut h = Harness::new();
    h.app.preferences.ask_import_options = false;
    prepare(&mut h);
    for tall in [40.0_f64, 60.0] {
        let text = step_template([tall, 10.0, tall], &[[0.0, 0.0, 0.0]]);
        let path = h.dir.join(format!("plate_{}.step", tall as i32)).to_string_lossy().into_owned();
        std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", SOLIDWORKS)).unwrap();
        h.app.open_path_async(&path);
        h.settle();
    }
    assert!((height(&h) - 60.0).abs() < 1e-6, "the second file is shown: {}", height(&h));
    assert!(h.widget("Stand this part up?").is_some(), "with its offer");
    h
}

fn show_tab(h: &mut Harness, index: usize) {
    let r = h.call("ui.documents", json!({"action": "switch", "index": index}));
    assert_eq!(r["ok"], json!(true), "{r}");
    h.frames(3);
}

/// Several files opened at once each ask in their own tab (#6990): the second file's offer took the
/// first one's place, so the first stayed on its back and was never offered again.
#[test]
fn files_opened_together_are_each_offered_in_their_own_tab() {
    let mut h = two_plates_opened(|_| {});
    h.run(&json!([{"click": {"handle": "stand_up:stand"}}])).unwrap();
    h.frames(3);
    assert!((height(&h) - 10.0).abs() < 1e-6, "the second plate is stood up: {}", height(&h));
    show_tab(&mut h, 0);
    assert!((height(&h) - 40.0).abs() < 1e-6, "the first plate was not turned: {}", height(&h));
    assert!(h.widget("Stand this part up?").is_some(), "the first plate is still offered");
    h.run(&json!([{"click": {"handle": "stand_up:stand"}}])).unwrap();
    h.frames(3);
    assert!((height(&h) - 10.0).abs() < 1e-6, "the first plate is stood up: {}", height(&h));
    show_tab(&mut h, 1);
    assert!(h.app.stand_up.is_none(), "the second plate was answered");
    assert!((height(&h) - 10.0).abs() < 1e-6, "and is turned once: {}", height(&h));
}

/// "Don't ask again" ends the offers waiting in the other tabs too.
#[test]
fn dont_ask_again_in_one_tab_ends_the_offers_waiting_in_the_others() {
    // Turned back on in Preferences, the offer is for files opened after that.
    crate::support::run_parallel(&[false, true], |&turned_back_on| {
        let mut h = two_plates_opened(|_| {});
        h.run(&json!([{"click": {"handle": "stand_up:never"}}])).unwrap();
        h.frames(3);
        if turned_back_on {
            let r = h.call("ui.prefs", json!({"offer_stand_up": true}));
            assert_eq!(r["ok"], json!(true), "{r}");
        }
        show_tab(&mut h, 0);
        assert!(h.app.stand_up.is_none(), "asked again in the first plate's tab (turned back on: {turned_back_on})");
        assert!((height(&h) - 40.0).abs() < 1e-6, "not turned: {}", height(&h));
    });
}

/// An offer goes with the design it was for (#6990). Left over the next design, its "Stand it up"
/// turned a part that had nothing to do with the file.
#[test]
fn the_offer_goes_when_its_design_is_closed_or_replaced() {
    crate::support::run_parallel(&["ui.documents close", "file.new"], |&replace| {
        let mut h = opened_box(ON_ITS_BACK, SOLIDWORKS, |_| {});
        assert!(h.app.stand_up.is_some(), "offered");
        if replace == "file.new" {
            h.app.run("file.new", json!({})).unwrap();
        } else {
            h.call("ui.documents", json!({"action": "close", "index": 0, "force": true}));
        }
        h.frames(3);
        assert!(h.app.stand_up.is_none() && h.widget("Stand this part up?").is_none(), "{replace}: the offer is still up");
        h.app.run("component.create", json!({"name": "Post"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 80})).unwrap();
        let r = h.call("ui.prefs", json!({"stand_up": true}));
        assert_eq!(r["ok"], json!(false), "{replace}: nothing waits for an answer: {r}");
        assert!((height(&h) - 80.0).abs() < 1e-6, "{replace}: the post was turned: {}", height(&h));
    });
}

/// The note has its whole time again when its tab is shown again: it does not run out unseen.
#[test]
fn the_notes_time_starts_again_when_its_tab_is_shown_again() {
    let mut h = opened_box(ON_ITS_BACK, UNKNOWN, |_| {});
    let since = h.app.stand_up_note_since.expect("the note's clock started when it was drawn");
    // As if it had been up for all but half a second of its time.
    h.app.stand_up_note_since = Some(since - solidcraft_ui_egui::stand_up::NOTE_SECONDS + 0.5);
    let r = h.call("ui.documents", json!({"action": "new"}));
    assert_eq!(r["ok"], json!(true), "{r}");
    h.frames(60);
    assert!(!painted(&h, "Did this part open the wrong way up?"), "the new design was asked about");
    show_tab(&mut h, 0);
    h.frames(60);
    assert!(h.app.stand_up.is_some() && h.app.stand_up_note, "the note ran out while another design was shown");
    assert!(painted(&h, "Did this part open the wrong way up?"));
}
