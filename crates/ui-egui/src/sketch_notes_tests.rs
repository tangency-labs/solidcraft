//! Sketch notes in the view: written, read, changed and marked on the geometry they belong to.

use super::*;
use crate::scenario::Harness;
use serde_json::Value;

/// A sketch being edited, seen from the top: `l1` from 0,0 to 60,0 and `c1` round 30,40.
fn drawn() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.line", json!({"points": [[0, 0], [60, 0]], "infer": false})),
        ("sketch.circle.center", json!({"center": [30, 40], "radius": 10})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    (h, sketch)
}

fn step(h: &mut Harness, step: Value) {
    h.step(&step).unwrap_or_else(|e| panic!("{step}: {e}"));
    h.frames(3);
}

fn on(h: &Harness, sketch: u64, entity: &str) -> Option<String> {
    note(&h.app, sketch, entity).map(str::to_owned)
}

fn shown(h: &Harness) -> Option<(String, bool)> {
    h.app.viewport.sketch_note.as_ref().map(|open| (open.text.clone(), open.typing))
}

/// The line's id, picked where it is clicked.
const LINE: [f64; 2] = [15.0, 0.0];
const EMPTY: [f64; 2] = [30.0, 15.0];

#[test]
fn a_note_is_written_on_the_selection_read_back_and_changed() {
    let (mut h, sketch) = drawn();
    h.app.start(sketch_note::WRITE);
    assert_eq!(shown(&h), None, "nothing is selected");

    step(&mut h, json!({"click": {"sketch": LINE}}));
    let (_, line) = selected(&h.app).expect("the line is selected");
    assert_eq!(shown(&h), None, "it has no note yet");
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(items.iter().any(|item| item.id == sketch_note::WRITE), "its menu offers one");
    h.app.start(sketch_note::WRITE);
    h.frames(3);
    step(&mut h, json!({"text": "Sits on the rail"}));
    step(&mut h, json!({"key": "Enter"}));
    assert_eq!(on(&h, sketch, &line).as_deref(), Some("Sits on the rail"));
    assert_eq!(shown(&h), Some(("Sits on the rail".into(), false)), "it stays in sight while the line is selected");

    // Something else selected: the box goes. The line again: it is back, with no key pressed.
    step(&mut h, json!({"click": {"sketch": EMPTY}}));
    assert_eq!(shown(&h), None);
    step(&mut h, json!({"click": {"sketch": LINE}}));
    assert_eq!(shown(&h), Some(("Sits on the rail".into(), false)));
    assert!(!h.ctx.egui_wants_keyboard_input(), "the keys are still the sketch's");

    // A click in it edits; Esc leaves the note as it was, and the sketch open and the line selected.
    let click = |h: &mut Harness| {
        let at = solidcraft_ui_registry::rect_of("viewport:sketch_note").expect("the box is drawn").center();
        step(h, json!({"click": [at.x, at.y]}));
    };
    click(&mut h);
    assert!(h.ctx.egui_wants_keyboard_input());
    step(&mut h, json!({"text": "XYZ"}));
    assert!(shown(&h).is_some_and(|(text, typing)| typing && text.contains("XYZ")));
    step(&mut h, json!({"key": "Escape"}));
    assert_eq!(on(&h, sketch, &line).as_deref(), Some("Sits on the rail"));
    assert_eq!(shown(&h), Some(("Sits on the rail".into(), false)));
    assert_eq!((h.app.session.active_sketch, selected(&h.app)), (Some(sketch), Some((sketch, line.clone()))));

    // A click elsewhere keeps what was typed, one undo step.
    click(&mut h);
    step(&mut h, json!({"text": "XYZ"}));
    step(&mut h, json!({"click": {"sketch": EMPTY}}));
    assert!(on(&h, sketch, &line).is_some_and(|text| text.contains("XYZ")));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(on(&h, sketch, &line).as_deref(), Some("Sits on the rail"));

    // Changed by someone else while the box is open, it follows; emptied, the note is deleted.
    step(&mut h, json!({"click": {"sketch": LINE}}));
    h.app.run(sketch_note::WRITE, json!({"entity": line, "text": "Moved"})).unwrap();
    h.frames(2);
    assert_eq!(shown(&h), Some(("Moved".into(), false)));
    let open = Open { owner: h.app.session.uid, sketch, entity: line.clone(), text: " ".into(), typing: true, focus: false };
    keep(&mut h.app, &open);
    h.frames(2);
    assert_eq!((on(&h, sketch, &line), shown(&h)), (None, None));
}

/// An agent clicks and types in a window that is behind another one.
#[test]
fn what_is_typed_in_a_window_without_the_focus_is_kept() {
    let (mut h, sketch) = drawn();
    h.app.run(sketch_note::WRITE, json!({"entity": "l1", "text": "Rail"})).unwrap();
    h.window_unfocused = true;
    step(&mut h, json!({"click": {"sketch": LINE}}));
    let at = solidcraft_ui_registry::rect_of("viewport:sketch_note").expect("the box is drawn").center();
    step(&mut h, json!({"click": [at.x, at.y]}));
    step(&mut h, json!({"text": "XYZ"}));
    step(&mut h, json!({"key": "Enter"}));
    assert!(on(&h, sketch, "l1").is_some_and(|text| text.contains("XYZ")));
}

#[test]
fn a_note_is_read_by_pointing_at_its_geometry() {
    let (mut h, _) = drawn();
    h.app.run(sketch_note::WRITE, json!({"entity": "l1", "text": "Sits on the rail"})).unwrap();
    let read = |h: &mut Harness, at: [f64; 2]| {
        step(h, json!({"move": {"sketch": at}}));
        h.frames(80);
        h.widget("Sits on the rail").is_some()
    };
    let coordinates = || solidcraft_ui_registry::rect_of("viewport:cursor_readout").is_some();
    assert!(!read(&mut h, EMPTY) && coordinates());
    assert!(read(&mut h, LINE), "with the marks off");
    assert!(!coordinates(), "the note takes the place of the cursor's coordinates");
    assert!(!read(&mut h, EMPTY) && coordinates());
}

/// In a small window the ribbon reaches down to the sketch.
#[test]
fn the_box_goes_below_its_geometry_when_the_ribbon_covers_the_place_above() {
    let (mut h, _) = drawn();
    let view = h.app.viewport.rect.unwrap();
    let (at, size) = (view.center(), vec2(200.0, 32.0));
    let above = box_pos(&h.app, at, size);
    assert!(above.y + size.y < at.y, "{above:?} at {at:?}");
    h.app.shell.ribbon_overlay = Some(Rect::from_min_max(view.min, pos2(view.right(), at.y - 10.0)));
    let below = box_pos(&h.app, at, size);
    assert!(below.y > at.y, "{below:?} at {at:?}");
}

#[test]
fn the_toggle_marks_what_has_a_note() {
    let (mut h, sketch) = drawn();
    h.app.run(sketch_note::WRITE, json!({"entity": "l1", "text": "Rail"})).unwrap();
    let key = |h: &Harness| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        hash_marks(&h.app, &mut hasher);
        hasher.finish()
    };
    let (off, before) = (key(&h), h.app.session.undo.len());
    assert!(marked(&h.app, sketch).is_none());
    h.app.start(sketch_note::HIGHLIGHTED);
    h.frames(2);
    let one = key(&h);
    assert!(one != off && marked(&h.app, sketch).is_some_and(|notes| notes.contains_key("l1")));
    assert_eq!(h.app.session.undo.len(), before, "it changes the view, not the design");
    h.app.run(sketch_note::WRITE, json!({"entity": "c1", "text": "Bore"})).unwrap();
    assert_ne!(key(&h), one, "a new note is marked at once");
    h.app.start(sketch_note::HIGHLIGHTED);
    assert_eq!(key(&h), off);
}

/// The box on `l1`, with `text` typed after what it has and not kept yet.
fn typing(h: &mut Harness, text: &str) {
    step(h, json!({"click": {"sketch": LINE}}));
    h.app.start(sketch_note::WRITE);
    h.frames(3);
    step(h, json!({"text": text}));
    assert!(shown(h).is_some_and(|(_, typing)| typing));
}

#[test]
fn a_cancelled_sketch_takes_the_note_being_typed_with_it() {
    let (mut h, sketch) = drawn();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.edit", json!({"sketch": sketch})).unwrap();
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    typing(&mut h, "Never mind");
    h.app.run("sketch.cancel", json!({})).unwrap();
    h.frames(3);
    assert_eq!((on(&h, sketch, "l1"), shown(&h)), (None, None));
}

#[test]
fn a_text_too_long_for_a_note_is_cut_where_it_is_typed_and_a_refused_one_says_so() {
    let (mut h, sketch) = drawn();
    typing(&mut h, &"x".repeat(MAX_NOTE_CHARS + 1));
    step(&mut h, json!({"key": "Enter"}));
    assert_eq!(on(&h, sketch, "l1").map(|text| text.len()), Some(MAX_NOTE_CHARS));
    let gone = Open { owner: h.app.session.uid, sketch, entity: "l99".into(), text: "a".into(), typing: true, focus: false };
    assert!(!keep(&mut h.app, &gone));
}

#[test]
fn the_box_stays_in_sight_when_the_middle_of_its_line_does_not() {
    let (mut h, _) = drawn();
    h.app.run(sketch_note::WRITE, json!({"entity": "l1", "text": "Rail"})).unwrap();
    step(&mut h, json!({"click": {"sketch": LINE}}));
    let inside = |h: &Harness| {
        let view = h.app.viewport.rect.unwrap();
        solidcraft_ui_registry::rect_of("viewport:sketch_note").is_some_and(|r| view.contains(r.center()))
    };
    assert!(inside(&h));
    // The view moved so that only the line's start is in it, then none of it.
    let half = h.app.cam.half_height();
    h.app.cam.target = Vec3::new(-half * 0.5, 0.0, 0.0);
    h.app.cam.distance *= 0.5;
    h.frames(3);
    assert!(inside(&h), "at what is in sight of the line");
    h.app.start(sketch_note::WRITE);
    h.app.cam.target = Vec3::new(-half * 20.0, 0.0, 0.0);
    h.frames(3);
    assert!(inside(&h), "what is typed stays in sight");
}

/// Each view draws the sketch; the letters typed go into one field.
#[test]
fn a_note_is_typed_once_with_the_view_split() {
    let (mut h, sketch) = drawn();
    assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
    h.settle();
    h.app.run("select.set", json!({"items": [{"type": "sketch_curve", "id": "l1"}]})).unwrap();
    h.app.start(sketch_note::WRITE);
    h.frames(3);
    step(&mut h, json!({"text": "Rail"}));
    step(&mut h, json!({"key": "Enter"}));
    assert_eq!(on(&h, sketch, "l1").as_deref(), Some("Rail"));
}

#[test]
fn a_noted_point_of_a_finished_sketch_is_marked() {
    let (mut h, sketch) = drawn();
    for at in [[5, 60], [25, 60]] {
        h.app.run("sketch.point", json!({"point": at})).unwrap();
    }
    let point = h.app.session.doc.sketch(sketch).unwrap().points.last().unwrap().id.clone();
    h.app.run(sketch_note::WRITE, json!({"entity": point, "text": "Hole"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(3);
    let marked = |h: &Harness| crate::viewport::standalone_points_of(&h.app, true);
    assert!(marked(&h).is_empty(), "the marks are off");
    h.app.start(sketch_note::HIGHLIGHTED);
    assert_eq!(marked(&h), [(sketch, Vec3::new(25.0, 60.0, 0.0))]);
}
