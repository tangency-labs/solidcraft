//! The Wrap to Face window: it opens from its command in a sketch, builds exactly the parameters
//! `sketch.wrap_to_face` takes, shows the command's refusal and its notes on curves that can lie over
//! each other or run past the face, leaves nothing behind when it is cancelled, and reopens on a wrap with its stored
//! values, OK changing that link in place and keeping what the window has no row for.

use cad_geom::vec_geom::Vec3Geom;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::sketch::{LinkSource, WrapPlace};

use super::*;
use crate::dialogs::apply_commands;
use crate::scenario::Harness;

fn run(h: &mut Harness, command: &str, p: Value) -> Value {
    h.app.run(command, p).unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// Settles the window and its live preview, which [`Harness::settle`] doesn't wait for.
fn settle(h: &mut Harness) {
    let began = std::time::Instant::now();
    h.settle();
    while h.app.preview.busy {
        assert!(began.elapsed().as_secs() < 120, "the preview doesn't end");
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.settle();
    }
}

/// A cylinder `Bar` of radius 10 from z = 0 to 40, the finished XY sketch `Flat` holding a rectangle
/// `wide` across and a line above it, and the sketch `Marks` being edited.
fn bar(wide: f64) -> Harness {
    let mut h = Harness::new();
    run(&mut h, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [wide, 0], [wide, 5], [0, 5]], "closed": true}));
    run(&mut h, "sketch.line", json!({"points": [[0, 8], [6, 8]]}));
    run(&mut h, "sketch.finish", json!({}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    h.settle();
    h
}

fn opts(h: &mut Harness) -> &mut WrapOpts {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Surface(Surf::Wrap(o))) => o,
        _ => panic!("not the Wrap to Face window"),
    }
}

fn pick(h: &mut Harness, label: &str, items: Vec<Sel>) {
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs.iter_mut().find(|i| i.label == label).unwrap().items = items;
}

fn on_bar(h: &Harness, p: Vec3) -> Sel {
    crate::dialogs::face_sel_on(&h.app.session, Some("Bar"), p).unwrap()
}

fn sketch_id(h: &Harness, name: &str) -> u64 {
    h.app.session.doc.features.iter().find(|f| f.name == name).unwrap().id
}

/// Curve `i` of the sketch `Flat`, as a pick in the view gives it.
fn drawn(h: &Harness, i: usize) -> Sel {
    let sketch = sketch_id(h, "Flat");
    let id = h.app.session.model.state().sketch(sketch).unwrap().sketch.curves[i].id.clone();
    Sel::ExternalSketchCurve { sketch, id }
}

fn sent(h: &Harness) -> Result<Value, String> {
    let mut commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap())?;
    assert_eq!(commands.len(), 1);
    let (command, p) = commands.remove(0);
    assert_eq!(command, COMMAND);
    Ok(p)
}

/// The window open with the whole of `Flat` and the bar's side picked.
fn filled(wide: f64) -> Harness {
    let mut h = bar(wide);
    h.app.start(COMMAND);
    settle(&mut h);
    let (curve, face) = (drawn(&h, 0), on_bar(&h, Vec3::new(10.0, 0.0, 20.0)));
    pick(&mut h, CURVES, vec![curve]);
    pick(&mut h, FACE, vec![face]);
    settle(&mut h);
    h
}

fn press(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    settle(h);
}

/// The wraps of the sketch being edited, as stored.
fn wraps(h: &Harness) -> Vec<(String, Vec<String>, WrapPlace)> {
    let sketch = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let wrap = |s: &LinkSource| match s {
        LinkSource::WrappedOnFace { curves, place, .. } => Some((curves.clone(), **place)),
        _ => None,
    };
    sketch.links.iter().filter_map(|l| wrap(&l.source).map(|(curves, place)| (l.id.clone(), curves, place))).collect()
}

/// It asks for each pick in words, then sends exactly what is picked and set, and OK makes the wrap.
#[test]
fn the_window_sends_what_is_picked_and_ok_makes_the_wrap() {
    let mut h = bar(12.0);
    h.app.start(COMMAND);
    settle(&mut h);
    assert_eq!(*opts(&mut h), WrapOpts::default());
    assert_eq!(sent(&h).unwrap_err(), tr!("ui.wrap_pick_curves"));
    let curve = drawn(&h, 0);
    pick(&mut h, CURVES, vec![curve]);
    assert_eq!(sent(&h).unwrap_err(), tr!("ui.wrap_pick_face"));
    let side = on_bar(&h, Vec3::new(10.0, 0.0, 20.0));
    let Sel::Face { point: at, .. } = side.clone() else { panic!("a face") };
    pick(&mut h, FACE, vec![side]);
    let plain = json!({"source": sketch_id(&h, "Flat"), "face": [at.x, at.y, at.z], "body": "Bar"});
    assert_eq!(sent(&h).unwrap(), plain);

    let there = on_bar(&h, Vec3::new(0.0, 10.0, 5.0));
    let Sel::Face { point: to, .. } = there.clone() else { panic!("a face") };
    pick(&mut h, ANCHOR, vec![there]);
    opts(&mut h).flip = true;
    let mut want = plain.clone();
    want["anchor"] = json!([to.x, to.y, to.z]);
    want["flip"] = json!(true);
    assert_eq!(sent(&h).unwrap(), want);

    // Only the picked curves: the line alone.
    opts(&mut h).picked_only = 1;
    let line = drawn(&h, 4);
    let Sel::ExternalSketchCurve { id, .. } = line.clone() else { panic!("a curve") };
    pick(&mut h, CURVES, vec![line]);
    want["curves"] = json!([id]);
    assert_eq!(sent(&h).unwrap(), want);
    settle(&mut h);
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].multi, "any number of curves");

    press(&mut h, "dialog:ok");
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let made = wraps(&h);
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].1.as_slice(), made[0].2.flip), ([id].as_slice(), true));
}

/// The window says which sketch is wrapped and which one gets the curves.
#[test]
fn the_window_names_both_sketches() {
    let mut h = bar(12.0);
    h.app.start(COMMAND);
    settle(&mut h);
    assert!(h.widget(&tr!("ui.wrap_into", into = "Marks")).is_some());
    let curve = drawn(&h, 0);
    pick(&mut h, CURVES, vec![curve]);
    settle(&mut h);
    assert!(h.widget(&tr!("ui.wrap_from_into", from = "Flat", into = "Marks")).is_some());
}

/// A flat face is refused in the command's words, and neither that nor Cancel changes the design.
#[test]
fn a_wrong_face_is_refused_and_cancel_leaves_nothing() {
    let mut h = filled(12.0);
    let before = h.app.session.doc.to_json();
    let top = on_bar(&h, Vec3::new(3.0, 0.0, 40.0));
    pick(&mut h, FACE, vec![top]);
    settle(&mut h);
    assert!(h.app.preview.error.as_deref().is_some_and(|e| e.contains("the face is flat")), "{:?}", h.app.preview.error);
    let wrapped = tr!("ui.wrap_from_into", from = "Flat", into = "Marks");
    assert!(h.widget(&wrapped).is_none(), "nothing is wrapped while it is refused");
    press(&mut h, "dialog:ok");
    assert!(h.app.dialog.is_some(), "the refusal keeps the window open");
    assert_eq!(h.app.session.doc.to_json(), before);
    let side = on_bar(&h, Vec3::new(10.0, 0.0, 20.0));
    pick(&mut h, FACE, vec![side]);
    settle(&mut h);
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    assert!(h.widget(&wrapped).is_some());
    press(&mut h, "dialog:cancel");
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), before);
}

/// Curves of two sketches, or of the sketch being edited, are no wrap.
#[test]
fn the_curves_are_of_one_other_sketch() {
    let mut h = filled(12.0);
    opts(&mut h).picked_only = 1;
    let (flat, marks) = (drawn(&h, 0), sketch_id(&h, "Marks"));
    pick(&mut h, CURVES, vec![Sel::ExternalSketchCurve { sketch: marks, id: "l1".into() }]);
    assert_eq!(sent(&h).unwrap_err(), tr!("ui.wrap_other_sketch"));
    pick(&mut h, CURVES, vec![flat, Sel::ExternalSketchCurve { sketch: marks + 100, id: "l1".into() }]);
    assert_eq!(sent(&h).unwrap_err(), tr!("ui.wrap_one_sketch"));
}

/// Curves that reach past a turn: the command's note shows with the preview and after OK.
#[test]
fn the_overlap_note_shows_in_the_window() {
    let mut h = filled(70.0);
    let note = h.app.preview.warning.clone().unwrap_or_default();
    assert!(note.contains("can lie over each other"), "{note} {:?}", h.app.preview.error);
    assert!(h.widget(&crate::i18n::tr_diagnostic(&note)).is_some());
    press(&mut h, "dialog:ok");
    let shown = h.app.status.as_ref().map(|(s, ..)| s.clone()).unwrap_or_default();
    assert_eq!(shown, note);
    let h = filled(12.0);
    assert_eq!(h.app.preview.warning, None);
}

/// Curves that run past the edge of the face: the window says so with the preview, beside the note on
/// a whole turn, and the status line after OK. Moved back onto the face, it says nothing.
#[test]
fn the_window_says_that_the_curves_run_past_the_face() {
    // The bar is 40 high; the sketch reaches 8 above its origin.
    let mut h = filled(12.0);
    let past = tr!("ui.wrap_past_face");
    assert!(!h.app.preview.wrap_past_face && h.widget(&past).is_none());
    let at = |h: &mut Harness, z: f64| {
        let face = on_bar(h, Vec3::new(10.0, 0.0, z));
        pick(h, FACE, vec![face]);
        settle(h);
    };
    at(&mut h, 38.0);
    assert!(h.app.preview.wrap_past_face, "{:?}", h.app.preview.error);
    assert!(h.widget(&past).is_some());
    at(&mut h, 20.0);
    assert!(!h.app.preview.wrap_past_face && h.widget(&past).is_none());
    at(&mut h, 38.0);
    press(&mut h, "dialog:ok");
    assert_eq!(h.app.status.as_ref().map(|(s, ..)| s.clone()), Some(past.to_string()));

    let mut h = filled(70.0);
    at(&mut h, 38.0);
    let note = h.app.preview.warning.clone().unwrap_or_default();
    assert!(note.contains("can lie over each other"), "{note}");
    assert!(h.widget(&crate::i18n::tr_diagnostic(&note)).is_some() && h.widget(&past).is_some());
    press(&mut h, "dialog:ok");
    assert_eq!(h.app.status.as_ref().map(|(s, ..)| s.clone()), Some(format!("{note} {past}")));
}

/// Edit shows the stored values. What the window has no row for, the turn and the sketch's own point,
/// and an anchor left alone go back exactly as they were, whatever else changes.
#[test]
fn edit_changes_the_wrap_in_place_and_keeps_its_turn() {
    let mut h = bar(12.0);
    let p = json!({"source": "Flat", "face": [10, 0, 20], "anchor": [0, 10, 12.3], "from": [1.1, 2.2], "angle": 33.3000000001});
    let link = run(&mut h, COMMAND, p)["link"].as_str().unwrap().to_string();
    settle(&mut h);
    let stored = wraps(&h).remove(0).2;
    assert!(edit(&mut h.app, &link));
    settle(&mut h);
    assert_eq!((opts(&mut h).picked_only, opts(&mut h).flip), (0, false));
    assert!(h.app.dialog.as_ref().unwrap().inputs.iter().all(|i| i.items.len() == 1), "every pick is shown");
    assert!(h.widget(&tr!("ui.wrap_turned", angle = "33.3000000001")).is_some());
    let p = sent(&h).unwrap();
    assert_eq!((&p["angle"], &p["from"], &p["link"]), (&json!(33.3000000001), &json!([1.1, 2.2]), &json!(link)));
    assert_eq!(p["anchor"], json!([stored.anchor.x, stored.anchor.y, stored.anchor.z]));
    assert!(p.get("curves").is_none(), "still the whole sketch: {p}");
    opts(&mut h).flip = true;
    press(&mut h, "dialog:ok");
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let made = wraps(&h);
    assert_eq!((made.len(), &made[0].0), (1, &link));
    assert_eq!(made[0].2, WrapPlace { flip: true, ..stored });
    // A wrap that isn't turned says nothing of it, and a new window has forgotten the old wrap.
    run(&mut h, COMMAND, json!({"source": "Flat", "face": [10, 0, 20], "link": link}));
    assert!(edit(&mut h.app, &link));
    settle(&mut h);
    assert!(h.widget(&tr!("ui.wrap_turned", angle = "0")).is_none());
    press(&mut h, "dialog:cancel");
    h.app.start(COMMAND);
    settle(&mut h);
    assert_eq!(opts(&mut h).edited, None);
}

/// In a component that stands elsewhere the link is stored in the component's frame: Edit still finds
/// its picks where the model is shown, and OK without a change leaves the wrap where it was.
#[test]
fn edit_finds_the_picks_of_a_wrap_in_a_moved_component() {
    let mut h = Harness::new();
    run(&mut h, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut h, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Bar"}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
    run(&mut h, "sketch.line", json!({"points": [[0, 0], [12, 0], [12, 5], [0, 5]], "closed": true}));
    run(&mut h, "sketch.finish", json!({}));
    run(&mut h, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut h, "component.capture_position", json!({}));
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    settle(&mut h);
    let link = run(&mut h, COMMAND, json!({"source": "Flat", "face": [110, 0, 20], "anchor": [100, 10, 12]}))["link"].as_str().unwrap().to_string();
    settle(&mut h);
    let stored = wraps(&h).remove(0).2;
    assert!((stored.anchor - Vec3::new(0.0, 10.0, 12.0)).len() < 1e-9, "in the component's frame: {:?}", stored.anchor);
    assert!(edit(&mut h.app, &link));
    settle(&mut h);
    assert!(h.app.dialog.as_ref().unwrap().inputs.iter().all(|i| i.items.len() == 1), "every pick is shown");
    let p = sent(&h).unwrap();
    let sent_at = |key: &str| {
        let at = |i: usize| p[key][i].as_f64().unwrap();
        Vec3::new(at(0), at(1), at(2))
    };
    assert!((sent_at("face") - Vec3::new(110.0, 0.0, 20.0)).len() < 1e-6, "{p}");
    assert!((sent_at("anchor") - Vec3::new(100.0, 10.0, 12.0)).len() < 1e-9, "{p}");
    press(&mut h, "dialog:ok");
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let now = wraps(&h).remove(0).2;
    assert!((now.anchor - stored.anchor).len() < 1e-9, "{:?} {:?}", now.anchor, stored.anchor);
}

/// The place on the face can stay empty: the first click on the face is not followed by a second.
#[test]
fn the_place_on_the_face_is_optional() {
    let which: Vec<bool> = inputs().iter().map(optional).collect();
    assert_eq!(which, [false, false, true]);
}

/// The definition binds in both modes.
#[test]
fn the_definition_accounts_for_every_parameter() {
    let Registration::Interactive { command, modes, .. } = registration().unwrap() else { panic!("a window") };
    assert_eq!((command, modes.len()), (COMMAND, 2));
}
