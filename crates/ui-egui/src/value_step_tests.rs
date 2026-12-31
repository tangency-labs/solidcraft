use egui::{Event, Key, Modifiers, MouseWheelUnit, TouchPhase, pos2, vec2};
use serde_json::json;

use super::*;
use crate::SolveApp;
use crate::scenario::Harness;

#[test]
fn plain_numbers_step_in_the_unit_they_are_written_in() {
    for (text, tenths, want) in [
        ("20 mm", 10, "21 mm"),
        ("20mm", -10, "19mm"),
        ("20", 100, "30"),
        ("2.5", 1, "2.6"),
        ("2", 1, "2.1"),
        ("2.25 mm", 10, "3.25 mm"),
        ("0.5 mm", -10, "-0.5 mm"),
        ("-0.5", 10, "0.5"),
        ("-1", 10, "0"),
        ("-0.1", 1, "0.0"),
        ("  45 deg ", 10, "  46 deg "),
        ("90°", -100, "80°"),
        ("1 in", 1, "1.1 in"),
        ("12 µm", 10, "13 µm"),
        ("+5", 10, "6"),
        (".5", 10, "1.5"),
        ("4", 30, "7"),
        ("2,5 mm", 10, "3,5 mm"),
        ("2,5", 1, "2,6"),
        ("-0,5", 5, "0,0"),
        ("20\"", 10, "21\""),
        ("3 ′", -10, "2 ′"),
        ("12 inch", 100, "22 inch"),
        ("−5 mm", 10, "-4 mm"),
        ("–2,5", -10, "-3,5"),
    ] {
        assert_eq!(stepped(text, tenths).as_deref(), Some(want), "{text:?} by {tenths} tenths");
    }
}

#[test]
fn anything_but_a_plain_number_is_left_as_typed() {
    for text in [
        "",
        "  ",
        "width",
        "width / 2",
        "20 mm + 1",
        "2 * 3",
        "1e3",
        "1,5,3",
        "2,",
        ",5",
        "2 1/8\"",
        "20 widths",
        "mm",
        "-",
        ".",
        "1.2.3",
        "20 mm mm",
        "10–20 mm",
        "inf",
        "NaN",
    ] {
        assert_eq!(stepped(text, 10), None, "{text:?}");
    }
    // Hostile input stays a string: no panic, nothing infinite.
    assert_eq!(stepped(&"9".repeat(400), 10), None);
    assert!(stepped("1", i64::MAX).is_some());
    assert!(stepped("1", i64::MIN).is_some());
}

/// One focused value field (a dialog's, through `params_dialog::complete`) in a scroll area taller
/// than the window, with value stepping on (`Field::new`) or off as by default (`Field::off`).
struct Field {
    on: bool,
    wheel_on: bool,
    widget_enabled: bool,
    ctx: egui::Context,
    app: SolveApp,
    text: String,
    id: egui::Id,
    changed: bool,
    rect: egui::Rect,
    scroll: egui::Id,
}

impl Field {
    fn new(text: &str) -> Self {
        Self::with_options(text, true, true)
    }

    fn off(text: &str) -> Self {
        Self::with_options(text, false, true)
    }

    fn hover(text: &str, on: bool) -> Self {
        let mut f = Self::with_options(text, on, false);
        f.frame(Vec::new());
        f
    }

    fn with_options(text: &str, on: bool, focus: bool) -> Self {
        let ctx = egui::Context::default();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        crate::params_dialog::publish(&mut app, &ctx);
        let id = egui::Id::unique("value_step_test_field");
        let mut f = Self {
            on,
            wheel_on: on,
            widget_enabled: true,
            ctx,
            app,
            text: text.into(),
            id,
            changed: false,
            rect: egui::Rect::NOTHING,
            scroll: egui::Id::NULL,
        };
        if focus {
            f.ctx.memory_mut(|m| m.request_focus(id));
        }
        f.frame(Vec::new());
        f.frame(Vec::new());
        f
    }

    fn frame(&mut self, events: Vec<Event>) {
        let mut out = self.ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))), events, ..Default::default() },
            |ui| {
                crate::expression_complete::begin_frame(ui.ctx());
                configure(ui.ctx(), self.on, self.wheel_on, self.app.preferences.wheel_focused_only);
                set_fine_key(ui.ctx(), self.app.preferences.fine_step_key);
                crate::params_dialog::publish(&mut self.app, ui.ctx());
                self.scroll = egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        ui.add_enabled_ui(self.widget_enabled, |ui| {
                            let r = ui.add(egui::TextEdit::singleline(&mut self.text).id(self.id));
                            self.changed = crate::params_dialog::complete(ui, &r, &mut self.text);
                            self.rect = r.rect;
                        });
                        ui.add_space(1000.0);
                    })
                    .id;
            },
        );
        out.textures_delta.clear();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
    }

    fn wheel(&mut self, at: egui::Pos2, unit: MouseWheelUnit, dy: f32) {
        self.wheel_with(at, unit, dy, Modifiers::NONE);
    }

    fn wheel_with(&mut self, at: egui::Pos2, unit: MouseWheelUnit, dy: f32, modifiers: Modifiers) {
        let wheel = Event::MouseWheel { source: egui::MouseWheelSource::Unknown, unit, delta: vec2(0.0, dy), modifiers, phase: TouchPhase::Move };
        self.frame(vec![Event::PointerMoved(at), wheel]);
    }

    fn selection(&self) -> (usize, usize) {
        let r = egui::TextEdit::load_state(&self.ctx, self.id).unwrap().cursor.char_range().unwrap();
        let (a, b) = (r.primary.index.0, r.secondary.index.0);
        (a.min(b), a.max(b))
    }

    fn scrolled(&self) -> f32 {
        egui::scroll_area::State::load(&self.ctx, self.scroll).map_or(0.0, |s| s.clamped_offset().y)
    }
}

#[test]
fn keys_and_wheel_step_independently() {
    for arrows in [false, true] {
        for wheel in [false, true] {
            let mut field = Field::with_options("20 mm", arrows, true);
            field.wheel_on = wheel;
            field.key(Key::ArrowUp, Modifiers::SHIFT);
            field.key(Key::ArrowDown, Modifiers::ALT);
            assert_eq!(field.text, if arrows { "29.9 mm" } else { "20 mm" });
            let over = field.rect.center();
            field.wheel(over, MouseWheelUnit::Line, -1.0);
            for _ in 0..30 {
                field.frame(vec![Event::PointerMoved(over)]);
            }
            let expected = match (arrows, wheel) {
                (true, true) => "28.9 mm",
                (true, false) => "29.9 mm",
                (false, true) => "19 mm",
                (false, false) => "20 mm",
            };
            assert_eq!(field.text, expected);
            assert_eq!(field.scrolled() > 0.0, !wheel);

            let mut formula = Field::with_options("width / 2", arrows, true);
            formula.wheel_on = wheel;
            formula.key(Key::ArrowUp, Modifiers::NONE);
            formula.wheel(formula.rect.center(), MouseWheelUnit::Line, 1.0);
            assert_eq!(formula.text, "width / 2");
        }
    }
}

#[test]
fn old_settings_and_control_requests_still_set_both_inputs() {
    let mut h = Harness::new();
    for on in [true, false] {
        for focused_only in [false, true] {
            let old: crate::prefs::Prefs = serde_json::from_value(json!({"step_values":on,"wheel_focused_only":focused_only})).unwrap();
            assert_eq!((old.wheel_steps_values(), old.wheel_focused_only), (on, focused_only));
        }
        crate::prefs::set(&mut h.app, &json!({"step_values":on,"step_values_wheel":!on})).unwrap();
        let saved = serde_json::to_value(&h.app.preferences).unwrap();
        let loaded: crate::prefs::Prefs = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded.step_values, on);
        assert_eq!(loaded.wheel_steps_values(), !on);
        crate::prefs::set(&mut h.app, &json!({"step_values":on})).unwrap();
        assert_eq!(h.app.preferences.wheel_steps_values(), on);
    }
}

#[test]
fn arrows_step_a_focused_field_and_select_the_new_value() {
    let mut f = Field::new("20 mm");
    f.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(f.text, "21 mm");
    assert!(f.changed, "callers see the change");
    assert_eq!(f.selection(), (0, 5), "typing replaces the stepped value");
    f.key(Key::ArrowDown, Modifiers::NONE);
    f.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(f.text, "19 mm");
    f.key(Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(f.text, "29 mm", "Shift: ten");
    f.key(Key::ArrowDown, Modifiers::ALT);
    assert_eq!(f.text, "28.9 mm", "Alt: a tenth");
    f.key(Key::ArrowUp, Modifiers::COMMAND);
    assert_eq!(f.text, "28.9 mm", "Ctrl/Cmd keep the text cursor's Up");
    assert!(!f.changed);
}

#[test]
fn arrows_move_the_cursor_in_an_expression_and_leave_unfocused_fields_alone() {
    let mut f = Field::new("width / 2");
    f.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(f.text, "width / 2");
    assert_eq!(f.selection(), (0, 0), "Up moved the text cursor home, as in any text box");
    let mut f = Field::new("20 mm");
    f.ctx.memory_mut(|m| m.surrender_focus(f.id));
    f.frame(Vec::new());
    f.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(f.text, "20 mm");
}

#[test]
fn an_open_completion_list_keeps_the_arrows() {
    // A plain number's unit is a whole name, so the list only opens when asked for (Ctrl+Space).
    let mut f = Field::new("20 mm");
    f.key(Key::Space, Modifiers::CTRL);
    f.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(f.text, "20 mm", "the arrows go to the list while it shows");
    f.key(Key::Escape, Modifiers::NONE);
    f.ctx.memory_mut(|m| m.request_focus(f.id));
    f.frame(Vec::new());
    f.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(f.text, "19 mm", "with the list dismissed they step");
}

#[test]
fn the_wheel_over_a_focused_field_steps_it_instead_of_scrolling() {
    let mut f = Field::new("20 mm");
    let over = f.rect.center();
    f.wheel(over, MouseWheelUnit::Line, 1.0);
    assert_eq!(f.text, "21 mm", "a notch up steps up");
    f.wheel(over, MouseWheelUnit::Line, -2.0);
    assert_eq!(f.text, "19 mm");
    // A trackpad's points add up to a notch (a line's worth) before the value moves.
    let speed = f.ctx.options(|o| o.input_options.line_scroll_speed);
    for _ in 0..3 {
        f.wheel(over, MouseWheelUnit::Point, speed / 4.0);
    }
    assert_eq!(f.text, "19 mm");
    f.wheel(over, MouseWheelUnit::Point, speed / 4.0);
    assert_eq!(f.text, "20 mm");
    for _ in 0..30 {
        f.frame(vec![Event::PointerMoved(over)]);
    }
    assert_eq!(f.scrolled(), 0.0, "the panel under the field did not scroll");
    // Off the field the wheel scrolls as before and leaves the value.
    f.wheel(pos2(over.x, over.y + 120.0), MouseWheelUnit::Line, -3.0);
    for _ in 0..30 {
        f.frame(Vec::new());
    }
    assert_eq!(f.text, "20 mm");
    assert!(f.scrolled() > 0.0, "the panel scrolls off the field");
}

/// An edge Flange dialog open on a 100 x 60 base flange, its Height box (10 mm) beside the edge,
/// with value stepping `on` or off.
fn edge_flange(on: bool) -> Harness {
    let mut h = Harness::new();
    h.app.preferences.step_values = on;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sk = h.app.session.doc.features[0].id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: sk, index: 0 }];
    h.app.start("sheet.flange");
    let d = h.app.dialog.take().unwrap();
    for (id, p) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&id, p).unwrap();
    }
    let edge = crate::dialogs::edge_sel(&h.app.session, cad_values::Vec3::new(50.0, 0.0, 2.5)).unwrap();
    h.app.session.selection = vec![edge];
    h.step(&json!({"start": "sheet.flange"})).unwrap();
    h.frames(6);
    assert_eq!(flange(&h), (1, "10 mm".into(), String::new()), "an edge flange, 10 mm high");
    h
}

/// The open Flange dialog's type, height and bend radius.
fn flange(h: &Harness) -> (usize, String, String) {
    match &h.app.dialog.as_ref().unwrap().kind {
        crate::dialogs::Kind::Sheet(crate::dialogs_sheet::Sm::Flange { ty, height, radius, .. }) => (*ty, height.clone(), radius.clone()),
        _ => panic!("flange dialog"),
    }
}

/// #2320 as reported: in an edge Flange, the Height box beside the edge and the Bend Radius row
/// both take Up/Down and the wheel, and OK makes the stepped flange.
#[test]
fn flange_height_and_bend_radius_step_with_arrows_and_wheel() {
    let mut h = edge_flange(true);
    // The box sits at the arrow's tip, so it moves as the height does.
    let at = |h: &Harness| h.ctx.read_response(egui::Id::unique("sc_canvas_value")).expect("the Height box beside the edge").rect.center();
    let height = at(&h);
    h.step(&json!({"click": [height.x, height.y]})).unwrap();
    h.step(&json!({"key": "ArrowUp"})).unwrap();
    h.frames(2);
    assert_eq!(flange(&h).1, "11 mm");
    h.step(&json!({"key": "ArrowUp", "shift": true})).unwrap();
    h.frames(2);
    assert_eq!(flange(&h).1, "21 mm");
    // Close in, then notch after notch at one spot: the box stays under the pointer while its arrow
    // shrinks, so every notch steps it and none reaches the camera.
    h.call("ui.camera", json!({"target": [50, 0, 15], "distance": 40}));
    h.frames(4);
    let rect = h.ctx.read_response(egui::Id::unique("sc_canvas_value")).unwrap().rect;
    let tip = h.at(&json!({"handle": "arrow"})).unwrap()[1];
    let cam = h.app.cam;
    for _ in 0..4 {
        h.call("ui.scroll", json!({"x": rect.center().x, "y": rect.center().y, "delta": -40.0}));
        h.frames(2);
    }
    assert_eq!(flange(&h).1, "17 mm", "four notches down");
    assert_eq!(h.app.cam, cam, "the view did not zoom");
    let moved = (h.at(&json!({"handle": "arrow"})).unwrap()[1] - tip).abs();
    assert!(moved > f64::from(rect.height()), "the tip moved {moved}, further than the box is tall");
    // The Bend Radius row (under Advanced) is found by its label, empty ("from the rule") does not
    // step, a number does.
    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Bend Radius"}})).unwrap();
    h.step(&json!({"key": "ArrowUp"})).unwrap();
    h.frames(2);
    assert_eq!(flange(&h).2, "");
    h.step(&json!({"text": "2 mm"})).unwrap();
    h.step(&json!({"key": "ArrowUp"})).unwrap();
    h.frames(2);
    assert_eq!(flange(&h).2, "3 mm");
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames(2);
    let f = h.app.session.doc.features.last().unwrap();
    let solidcraft_engine::doc::FeatureKind::SheetFlange { height, radius, .. } = &f.kind else { panic!("flange feature: {:?}", f.kind) };
    assert_eq!((height.as_str(), radius.as_deref()), ("17 mm", Some("3 mm")));
}

/// #6477: with stepping on, a value field holding a number shows up and down arrows at its right
/// edge, and a click steps it as Up and Down do: one, ten with Shift; an empty field ("from the
/// rule") shows none, and with stepping off no field does. OK makes the stepped flange.
#[test]
fn value_field_arrows_step_the_number_on_a_click() {
    for (on, wheel) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut h = edge_flange(on);
        h.app.preferences.step_values_wheel = Some(wheel);
        h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
        h.frames_after_preview(2);
        let up = json!({"handle": "dialog:Bend Radius up"});
        assert!(h.at(&up).is_err(), "an empty field shows no arrows (stepping {on})");
        h.step(&json!({"click": {"handle": "dialog:Bend Radius"}})).unwrap();
        h.step(&json!({"text": "2 mm"})).unwrap();
        h.frames_after_preview(2);
        if !on {
            assert!(h.at(&up).is_err(), "stepping off: no arrows");
            continue;
        }
        // The dialog settles first (its height eases for a moment after a value changes its
        // rows), and the pointer rests on the field, so its arrows are drawn where they are now.
        let settle = |h: &mut crate::scenario::Harness| {
            h.frames_at_rest(0.5, 0.016);
            h.step(&json!({"move": {"handle": "dialog:Bend Radius"}})).unwrap();
            h.frames(2);
        };
        settle(&mut h);
        h.step(&json!({"click": up})).unwrap();
        h.frames_after_preview(2);
        assert_eq!(flange(&h).2, "3 mm", "up one");
        settle(&mut h);
        h.step(&json!({"click": up, "shift": true})).unwrap();
        h.frames_after_preview(2);
        assert_eq!(flange(&h).2, "13 mm", "up ten with Shift");
        settle(&mut h);
        h.step(&json!({"click": {"handle": "dialog:Bend Radius down"}, "shift": true})).unwrap();
        h.frames_after_preview(2);
        assert_eq!(flange(&h).2, "3 mm", "down ten with Shift");
        // Two clicks in quick succession each step, as a spinner is clicked. The pause lets the
        // dialog's place settle (on a new value it drops by its preview's rows and slides back
        // over about 0.12 s, Findings); with the harness's settle frames the second press comes
        // about 0.37 s after the first, outside egui's 0.3 s double-click time, so this checks
        // two separate clicks, not a double click.
        settle(&mut h);
        h.step(&json!({"click": up})).unwrap();
        h.frames_at_rest(0.25, 0.016);
        h.step(&json!({"move": {"handle": "dialog:Bend Radius"}})).unwrap();
        h.frames(1);
        h.step(&json!({"click": up})).unwrap();
        h.frames_after_preview(2);
        assert_eq!(flange(&h).2, "5 mm", "two quick clicks up");
        // OK once the dialog is back in its place, as above.
        h.frames_at_rest(0.5, 0.016);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(2);
        let f = h.app.session.doc.features.last().unwrap();
        let solidcraft_engine::doc::FeatureKind::SheetFlange { radius, .. } = &f.kind else {
            panic!(
                "flange feature: {:?}, preview error {:?}, dialog error {:?}",
                f.kind,
                h.app.preview.error,
                h.app.dialog.as_ref().map(|d| &d.error)
            )
        };
        assert_eq!(radius.as_deref(), Some("5 mm"));
    }
}

/// Pointing at a value field shows its arrows and moves nothing: every part of the dialog stands
/// where it stood with the pointer away.
#[test]
fn the_arrows_move_nothing_in_the_dialog() {
    let mut h = edge_flange(true);
    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.frames_after_preview(2);
    h.step(&json!({"click": {"handle": "dialog:Bend Radius"}})).unwrap();
    h.step(&json!({"text": "2 mm"})).unwrap();
    h.frames_after_preview(2);
    h.ctx.memory_mut(|m| m.stop_text_input());
    let up = json!({"handle": "dialog:Bend Radius up"});
    let parts = |h: &mut Harness| {
        h.frames_at_rest(0.5, 0.016);
        solidcraft_ui_registry::rects("dialog:")
    };
    h.step(&json!({"move": [5.0, 5.0]})).unwrap();
    let away = parts(&mut h);
    assert!(h.at(&up).is_err(), "no arrows with the pointer away");
    assert!(away.len() > 10, "the dialog's parts are published: {}", away.len());
    h.step(&json!({"move": {"handle": "dialog:Bend Radius"}})).unwrap();
    let over = parts(&mut h);
    assert!(h.at(&up).is_ok(), "the arrows show under the pointer");
    for (name, before) in &away {
        let now = over.iter().find(|(n, _)| n == name).map(|(_, r)| *r);
        assert_eq!(now, Some(*before), "{name}");
    }
}

/// #6477 review: a click on an arrow with modifiers that give Up and Down no step (Ctrl here)
/// leaves the value, as Ctrl+Up does, where it used to step by one; a plain click on the same
/// arrow after it still steps, so the arrow was reached.
#[test]
fn value_field_arrows_leave_the_value_with_ctrl_as_the_up_key_does() {
    let mut h = edge_flange(true);
    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.frames_after_preview(2);
    h.step(&json!({"click": {"handle": "dialog:Bend Radius"}})).unwrap();
    h.step(&json!({"text": "2 mm"})).unwrap();
    h.frames_after_preview(2);
    let up = json!({"handle": "dialog:Bend Radius up"});
    let settle = |h: &mut crate::scenario::Harness| {
        h.frames_at_rest(0.5, 0.016);
        h.step(&json!({"move": {"handle": "dialog:Bend Radius"}})).unwrap();
        h.frames(2);
    };
    settle(&mut h);
    h.step(&json!({"click": up, "ctrl": true})).unwrap();
    h.frames_after_preview(2);
    assert_eq!(flange(&h).2, "2 mm", "Ctrl+click: no step");
    settle(&mut h);
    h.step(&json!({"click": up})).unwrap();
    h.frames_after_preview(2);
    assert_eq!(flange(&h).2, "3 mm", "a plain click on the same arrow steps");
}

/// The Parameters window's expression boxes step too; Enter applies the stepped expression.
#[test]
fn parameter_expressions_step_and_apply() {
    let mut h = Harness::new();
    h.app.preferences.step_values = true;
    h.app.run("parameters.add", json!({"name": "width", "expression": "10 mm"})).unwrap();
    h.step(&json!({"start": "parameters.change"})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "param:width"}})).unwrap();
    h.frames(2);
    h.step(&json!({"key": "ArrowUp"})).unwrap();
    h.step(&json!({"key": "ArrowUp"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.params.as_ref().unwrap().editing.get("width").map(String::as_str), Some("12 mm"));
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.param("width").map(|p| p.expr.as_str()), Some("12 mm"));
}

/// Off, as by default, value fields behave as before: Up moves the text cursor home, the wheel
/// scrolls the panel under the field, and the box beside the geometry follows its arrow.
#[test]
fn off_by_default_the_keys_and_the_wheel_do_what_they_did() {
    assert!(!crate::prefs::Prefs::default().step_values);
    assert!(!serde_json::from_value::<crate::prefs::Prefs>(json!({})).unwrap().step_values, "saved preferences without it");
    let mut f = Field::off("20 mm");
    f.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!((f.text.as_str(), f.selection()), ("20 mm", (0, 0)), "Up moved the cursor home");
    let over = f.rect.center();
    f.wheel(over, MouseWheelUnit::Line, -3.0);
    for _ in 0..30 {
        f.frame(vec![Event::PointerMoved(over)]);
    }
    assert_eq!(f.text, "20 mm");
    assert!(f.scrolled() > 0.0, "the wheel scrolled the panel");

    let mut h = edge_flange(false);
    let at = h.ctx.read_response(egui::Id::unique("sc_canvas_value")).unwrap().rect.center();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.step(&json!({"key": "ArrowUp"})).unwrap();
    h.call("ui.scroll", json!({"x": at.x, "y": at.y, "delta": 40.0}));
    h.frames(2);
    assert_eq!(flange(&h).1, "10 mm", "neither Up nor the wheel stepped the Height box");
    // Typed with the pointer over the box, the box follows the arrow's tip as before.
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "40 mm"})).unwrap();
    h.frames(3);
    assert_eq!(flange(&h).1, "40 mm");
    let moved = h.ctx.read_response(egui::Id::unique("sc_canvas_value")).unwrap().rect.center();
    assert!((moved.y - at.y).abs() > 5.0, "the box moved with the arrow ({at:?} -> {moved:?})");
}

/// The preference is on Preferences › Design, and the control channel sets it.
#[test]
fn the_preference_is_on_the_design_page() {
    let mut h = Harness::new();
    crate::prefs::set(&mut h.app, &json!({"step_values": true})).unwrap();
    assert!(h.app.preferences.step_values);
    crate::prefs::set(&mut h.app, &json!({"step_values": false})).unwrap();
    h.call("ui.prefs", json!({"open": "Design"}));
    h.frames(3);
    // The row can be below the page's fold: scroll the page to it, as a user would, a little at a
    // time so the page's length doesn't matter.
    for _ in 0..40 {
        let window = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_prefs"))).unwrap();
        let row = crate::scenario::handle_at("prefs:step_values").expect("the Design page shows the row");
        if window.shrink(60.0).contains(row) {
            break;
        }
        let delta = if row.y > window.center().y { -60.0 } else { 60.0 };
        h.call("ui.scroll", json!({"x": window.center().x, "y": window.center().y, "delta": delta}));
        h.frames(10);
    }
    h.step(&json!({"click": {"handle": "prefs:step_values"}})).unwrap();
    h.frames(2);
    assert!(h.app.preferences.step_values, "the Design page's checkbox turns it on");
    assert!(!h.app.preferences.wheel_steps_values());
    let focus = "prefs:wheel_focused_only:focused";
    assert!(crate::scenario::handle_at(focus).is_none(), "the arrow buttons alone offer no choice for the wheel");
    h.step(&json!({"click": {"handle": "prefs:step_values_wheel"}})).unwrap();
    h.frames(2);
    assert!(h.app.preferences.wheel_steps_values());
    assert!(crate::scenario::handle_at(focus).is_some(), "the wheel's own checkbox does");
    assert!(h.app.preferences.step_values);
}

#[test]
fn hover_wheel_steps_unfocused_field_when_value_stepping_is_on() {
    let mut off = Field::hover("20 mm", false);
    let over_off = off.rect.center();
    off.wheel(over_off, MouseWheelUnit::Line, -3.0);
    for _ in 0..30 {
        off.frame(vec![Event::PointerMoved(over_off)]);
    }
    assert_eq!(off.text, "20 mm", "unfocused field does not step when value stepping is off");
    assert!(off.scrolled() > 0.0, "panel scrolls instead when value stepping is off");

    let mut on = Field::hover("20 mm", true);
    let over = on.rect.center();
    assert!(!on.ctx.memory(|m| m.has_focus(on.id)), "starts unfocused");
    on.wheel(over, MouseWheelUnit::Line, 1.0);
    assert_eq!(on.text, "21 mm", "hover wheel steps by 1 without focus");
    assert!(!on.ctx.memory(|m| m.has_focus(on.id)), "hover stepping does not steal focus");
    let wheel_mod = |modifiers: Modifiers, dy: f32| Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, dy),
        modifiers,
        phase: TouchPhase::Move,
    };
    on.frame(vec![Event::PointerMoved(over), wheel_mod(Modifiers::SHIFT, 1.0)]);
    assert_eq!(on.text, "31 mm", "Shift+hover wheel steps by 10");
    on.frame(vec![Event::PointerMoved(over), wheel_mod(Modifiers::ALT, -1.0)]);
    assert_eq!(on.text, "30.9 mm", "Alt+hover wheel steps by 0.1");
    for _ in 0..30 {
        on.frame(vec![Event::PointerMoved(over)]);
    }
    assert_eq!(on.scrolled(), 0.0, "panel does not scroll while hover-stepping");

    // Disabled fields are ignored.
    on.widget_enabled = false;
    on.frame(vec![Event::PointerMoved(over)]);
    on.wheel(over, MouseWheelUnit::Line, 1.0);
    assert_eq!(on.text, "30.9 mm", "disabled field does not step");

    // Expressions stay untouched.
    let mut expr = Field::hover("width / 2", true);
    let over_expr = expr.rect.center();
    expr.wheel(over_expr, MouseWheelUnit::Line, 1.0);
    assert_eq!(expr.text, "width / 2");
}

#[test]
fn flange_height_hover_scrolls_without_focus() {
    let mut h = edge_flange(true);
    let id = egui::Id::unique("sc_canvas_value");
    h.ctx.memory_mut(|m| m.surrender_focus(id));
    h.frames(2);
    assert!(!h.ctx.memory(|m| m.has_focus(id)), "Height box starts unfocused");
    h.call("ui.camera", json!({"target": [50, 0, 15], "distance": 40}));
    h.frames(4);
    let rect = h.ctx.read_response(id).unwrap().rect;
    let cam = h.app.cam;
    h.call("ui.scroll", json!({"x": rect.center().x, "y": rect.center().y, "delta": 40.0}));
    h.frames(2);
    assert_eq!(flange(&h).1, "11 mm", "hover notch up adds 1 mm without clicking");
    assert_eq!(h.app.cam, cam, "camera does not zoom");
    assert!(!h.ctx.memory(|m| m.has_focus(id)), "hover scroll does not steal focus");
    h.call("ui.scroll", json!({"x": rect.center().x, "y": rect.center().y, "delta": -80.0}));
    h.frames(2);
    assert_eq!(flange(&h).1, "9 mm", "two hover notches down step by 2 mm");
}

#[test]
fn length_field_steps_by_field_speed_hovered_and_focused() {
    let ctx = egui::Context::default();
    crate::params_dialog::install_expressions(&ctx);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut length_mm = 10.0_f64;

    let mut run = |length: &mut f64, events: Vec<Event>| -> (egui::Rect, egui::Id, bool) {
        let mut out_rect = egui::Rect::NOTHING;
        let mut out_id = egui::Id::NULL;
        let mut out_changed = false;
        let mut out = ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))), events, ..Default::default() },
            |ui| {
                crate::params_dialog::publish(&mut app, ui.ctx());
                let resp = crate::ui_kit::length_field(ui, length, "mm", 2);
                out_rect = resp.rect;
                out_id = resp.id;
                out_changed = resp.changed();
            },
        );
        out.textures_delta.clear();
        (out_rect, out_id, out_changed)
    };

    configure(&ctx, true, true, false);
    let _ = run(&mut length_mm, Vec::new());
    let (rect, id, _) = run(&mut length_mm, Vec::new());
    assert!(!ctx.memory(|m| m.has_focus(id)));

    let wheel = |dy: f32, modifiers: Modifiers| Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, dy),
        modifiers,
        phase: TouchPhase::Move,
    };
    let (_, _, changed) = run(&mut length_mm, vec![Event::PointerMoved(rect.center()), wheel(1.0, Modifiers::NONE)]);
    assert!((length_mm - 10.5).abs() < 1e-9, "hovered notch adds 0.5 mm (field speed), got {length_mm}");
    assert!(changed);

    // Focus the length_field and verify wheel and arrow keys step by the same field speed (and Shift/Alt).
    ctx.memory_mut(|m| m.request_focus(id));
    let _ = run(&mut length_mm, Vec::new());
    assert!(ctx.memory(|m| m.has_focus(id)));
    let (_, _, changed) = run(&mut length_mm, vec![Event::PointerMoved(rect.center()), wheel(1.0, Modifiers::NONE)]);
    assert!((length_mm - 11.0).abs() < 1e-9, "focused wheel notch adds 0.5 mm, got {length_mm}");
    assert!(changed);

    // With stepping disabled, the focused DragValue itself still handles unmodified keys.
    configure(&ctx, false, false, false);
    for (key, expected) in [(Key::ArrowUp, 11.5), (Key::ArrowDown, 11.0)] {
        let event = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let (_, _, changed) = run(&mut length_mm, vec![event]);
        assert!(changed && (length_mm - expected).abs() < 1e-9, "{key:?} with the option off gave {length_mm}");
    }
    configure(&ctx, true, true, false);

    let (_, _, changed) =
        run(&mut length_mm, vec![Event::Key { key: Key::ArrowUp, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!((length_mm - 11.5).abs() < 1e-9, "focused ArrowUp adds 0.5 mm, got {length_mm}");
    assert!(changed);

    let _ =
        run(&mut length_mm, vec![Event::Key { key: Key::ArrowUp, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT }]);
    assert!((length_mm - 16.5).abs() < 1e-9, "focused Shift+ArrowUp adds 5.0 mm, got {length_mm}");

    let _ =
        run(&mut length_mm, vec![Event::Key { key: Key::ArrowDown, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT }]);
    assert!((length_mm - 16.45).abs() < 1e-9, "focused Alt+ArrowDown subtracts 0.05 mm, got {length_mm}");
}

#[test]
fn scalar_and_fraction_fields_step_by_field_speed() {
    let ctx = egui::Context::default();
    crate::params_dialog::install_expressions(&ctx);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut ior = 1.5_f64;
    let mut frac = 0.5_f64;

    let mut run = |ior: &mut f64, frac: &mut f64, events: Vec<Event>| -> (egui::Rect, egui::Rect) {
        let mut scalar_rect = egui::Rect::NOTHING;
        let mut frac_rect = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))), events, ..Default::default() },
            |ui| {
                crate::params_dialog::publish(&mut app, ui.ctx());
                configure(ui.ctx(), true, true, false);
                scalar_rect = crate::ui_kit::scalar_field(ui, ior, 1.0..=3.0).rect;
                frac_rect = crate::ui_kit::fraction_field(ui, frac).rect;
            },
        );
        out.textures_delta.clear();
        (scalar_rect, frac_rect)
    };

    let _ = run(&mut ior, &mut frac, Vec::new());
    let (scalar_rect, frac_rect) = run(&mut ior, &mut frac, Vec::new());
    let wheel = |modifiers: Modifiers| Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, 1.0),
        modifiers,
        phase: TouchPhase::Move,
    };
    let _ = run(&mut ior, &mut frac, vec![Event::PointerMoved(scalar_rect.center()), wheel(Modifiers::NONE)]);
    assert!((ior - 1.51).abs() < 1e-9, "scalar_field steps by 0.01 speed, got {ior}");
    let _ = run(&mut ior, &mut frac, vec![Event::PointerMoved(scalar_rect.center()), wheel(Modifiers::SHIFT)]);
    assert!((ior - 1.61).abs() < 1e-9, "Shift steps scalar_field by 0.1, got {ior}");
    let _ = run(&mut ior, &mut frac, vec![Event::PointerMoved(frac_rect.center()), wheel(Modifiers::NONE)]);
    assert!((frac - 0.51).abs() < 1e-9, "fraction_field steps by 0.01 speed, got {frac}");
    let _ = run(&mut ior, &mut frac, vec![Event::PointerMoved(frac_rect.center()), wheel(Modifiers::ALT)]);
    assert!((frac - 0.511).abs() < 1e-9, "Alt steps fraction_field by 0.001, got {frac}");
}

#[test]
fn integer_number_field_stepping_is_independent_of_frame_batching() {
    let run_case = |events_per_case: Vec<Vec<Event>>| -> u32 {
        let ctx = egui::Context::default();
        crate::params_dialog::install_expressions(&ctx);
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let mut seed = 10_u32;

        let mut step = |seed: &mut u32, events: Vec<Event>| -> egui::Rect {
            let mut rect = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))), events, ..Default::default() },
                |ui| {
                    crate::params_dialog::publish(&mut app, ui.ctx());
                    configure(ui.ctx(), true, true, false);
                    rect = crate::ui_kit::number_field(ui, seed, 0..=100, 2.5, "").rect;
                },
            );
            out.textures_delta.clear();
            rect
        };

        let _ = step(&mut seed, Vec::new());
        let rect = step(&mut seed, Vec::new());
        for mut batch in events_per_case {
            let mut frame_events = vec![Event::PointerMoved(rect.center())];
            frame_events.append(&mut batch);
            let _ = step(&mut seed, frame_events);
        }
        seed
    };

    let notch = || Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, 1.0),
        modifiers: Modifiers::NONE,
        phase: TouchPhase::Move,
    };
    let batched = run_case(vec![vec![notch(), notch()]]);
    let separate = run_case(vec![vec![notch()], vec![notch()]]);
    assert_eq!(batched, 15);
    assert_eq!(separate, 15, "two 2.5 notches across separate frames must equal two in one frame");
}

#[test]
fn canvas_value_box_label_and_expression_do_not_block_camera_wheel() {
    let ctx = egui::Context::default();
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut literal = "20 mm".to_owned();
    let mut expr = "width / 2".to_owned();
    let mut literal_rect = egui::Rect::NOTHING;
    let mut label_rect = egui::Rect::NOTHING;
    let mut expr_rect = egui::Rect::NOTHING;

    let mut run = || {
        let mut out = ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 300.0))), ..Default::default() },
            |ui| {
                crate::expression_complete::begin_frame(ui.ctx());
                crate::params_dialog::publish(&mut app, ui.ctx());
                configure(ui.ctx(), true, true, false);
                ui.horizontal(|ui| {
                    label_rect = ui.label("Distance").rect;
                    let r1 = ui.add(egui::TextEdit::singleline(&mut literal).id(egui::Id::unique("wheel_target_lit")));
                    crate::params_dialog::complete(ui, &r1, &mut literal);
                    literal_rect = r1.rect;
                    let r2 = ui.add(egui::TextEdit::singleline(&mut expr).id(egui::Id::unique("wheel_target_expr")));
                    crate::params_dialog::complete(ui, &r2, &mut expr);
                    expr_rect = r2.rect;
                });
            },
        );
        out.textures_delta.clear();
    };

    run();
    assert!(covers_wheel_target(&ctx, literal_rect.center()), "plain-number canvas box owns wheel");
    assert!(!covers_wheel_target(&ctx, label_rect.center()), "label does not block camera navigation");
    assert!(!covers_wheel_target(&ctx, expr_rect.center()), "non-literal expression does not block camera navigation");
}

#[test]
fn focused_only_leaves_unfocused_fields_to_the_panel_and_drops_partial_notches() {
    let mut f = Field::new("20 mm");
    f.app.preferences.wheel_focused_only = true;
    let at = f.rect.center();
    f.wheel(at, MouseWheelUnit::Line, 1.0);
    assert_eq!(f.text, "21 mm");
    f.wheel(at, MouseWheelUnit::Line, 0.75);
    f.ctx.memory_mut(|m| m.surrender_focus(f.id));
    assert!(!covers_wheel_target(&f.ctx, at), "last frame's field no longer owns the wheel");
    f.frame(vec![Event::PointerMoved(at)]);
    f.ctx.memory_mut(|m| m.request_focus(f.id));
    f.wheel(at, MouseWheelUnit::Line, 0.5);
    assert_eq!(f.text, "21 mm", "partial notches do not survive a loss of focus");
    f.wheel(at, MouseWheelUnit::Line, -1.5);
    assert_eq!(f.text, "20 mm");
    f.ctx.memory_mut(|m| m.surrender_focus(f.id));
    f.wheel(at, MouseWheelUnit::Line, -3.0);
    for _ in 0..30 {
        f.frame(vec![Event::PointerMoved(at)]);
    }
    assert_eq!(f.text, "20 mm");
    assert!(f.scrolled() > 0.0, "the panel received the wheel");
}

#[test]
fn focused_only_steps_the_canvas_field_after_a_click() {
    let mut h = edge_flange(true);
    h.call("ui.prefs", json!({"wheel_focused_only":true, "smooth_wheel_zoom":false}));
    let id = egui::Id::unique("sc_canvas_value");
    h.ctx.memory_mut(|m| m.surrender_focus(id));
    h.frames(3);
    let at = h.ctx.read_response(id).unwrap().rect.center();
    assert!(!covers_wheel_target(&h.ctx, at));
    let before = h.app.cam;
    h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":40.0}));
    h.frames(4);
    assert_eq!(flange(&h).1, "10 mm");
    assert!(h.app.cam.distance < before.distance, "the wheel over the inactive field zooms the view");
    let at = h.ctx.read_response(id).unwrap().rect.center();
    h.step(&json!({"click":[at.x,at.y]})).unwrap();
    h.frames(3);
    assert!(covers_wheel_target(&h.ctx, at));
    let cam = h.app.cam;
    h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":40.0}));
    h.frames(2);
    assert_eq!(flange(&h).1, "11 mm");
    assert_eq!(h.app.cam, cam);
}

#[test]
fn the_wheel_focus_choice_is_opt_in_and_resets_with_design() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1280,"height":720}));
    h.call("ui.prefs", json!({"open":"Design","language":"en","step_values":true}));
    h.frames(5);
    assert!(!h.app.preferences.wheel_focused_only);
    let focus = "prefs:wheel_focused_only:focused";
    crate::prefs::reveal_preference(&mut h, focus);
    h.step(&json!({"click":{"handle":focus}})).unwrap();
    h.frames(2);
    assert!(h.app.preferences.wheel_focused_only);
    h.call("ui.resize", json!({"width":900,"height":600}));
    h.frames(5);
    for (target, expected) in [("prefs:wheel_focused_only:hover", false), (focus, true)] {
        crate::prefs::reveal_preference(&mut h, target);
        h.step(&json!({"click":{"handle":target}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.preferences.wheel_focused_only, expected);
    }
    h.call("ui.prefs", json!({"button":"apply"}));
    let saved = h.app.prefs();
    let mut other = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    other.load_prefs(&saved);
    assert!(other.preferences.step_values && other.preferences.wheel_focused_only);
    h.call("ui.prefs", json!({"open":"Design","button":"defaults"}));
    assert!(!h.app.preferences.wheel_focused_only);
    h.call("ui.prefs", json!({"button":"cancel"}));
    assert!(h.app.preferences.wheel_focused_only);
}

#[test]
fn focused_only_steps_a_drag_or_type_number_only_during_its_edit() {
    let ctx = egui::Context::default();
    crate::params_dialog::install_expressions(&ctx);
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut run = |length: &mut f64, events: Vec<Event>| {
        let mut field = None;
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            crate::params_dialog::publish(&mut app, ui.ctx());
            configure(ui.ctx(), true, true, true);
            field = Some(crate::ui_kit::length_field(ui, length, "mm", 2));
        });
        out.textures_delta.clear();
        field.unwrap()
    };
    let mut length = 10.0;
    let field = run(&mut length, vec![]);
    let notch = || {
        vec![
            Event::PointerMoved(field.rect.center()),
            Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, 1.0),
                modifiers: Modifiers::NONE,
                phase: TouchPhase::Move,
            },
        ]
    };
    assert!(!run(&mut length, notch()).changed());
    assert_eq!(length, 10.0);
    ctx.memory_mut(|m| m.request_focus(field.id));
    run(&mut length, vec![]);
    assert!(run(&mut length, notch()).changed());
    assert_eq!(length, 10.5);
    ctx.memory_mut(|m| m.surrender_focus(field.id));
    run(&mut length, notch());
    assert_eq!(length, 10.5);
}

/// The wheel on, the arrow buttons off, Focused only: the wheel steps the field being edited and
/// no other, Up/Down leave its number and no buttons show.
#[test]
fn focused_only_wheel_works_without_the_arrow_buttons() {
    let mut f = Field::off("20 mm");
    f.wheel_on = true;
    f.app.preferences.wheel_focused_only = true;
    let over = f.rect.center();
    f.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(f.text, "20 mm", "Up/Down follow the arrow setting");
    f.wheel(over, MouseWheelUnit::Line, 1.0);
    assert_eq!(f.text, "21 mm");
    assert!(covers_wheel_target(&f.ctx, over));
    f.ctx.memory_mut(|m| m.surrender_focus(f.id));
    assert!(!covers_wheel_target(&f.ctx, over));
    f.wheel(over, MouseWheelUnit::Line, -3.0);
    for _ in 0..30 {
        f.frame(vec![Event::PointerMoved(over)]);
    }
    assert_eq!(f.text, "21 mm", "a field without the keyboard keeps its number");
    assert!(f.scrolled() > 0.0, "the panel received the wheel");

    let mut h = edge_flange(false);
    h.call("ui.prefs", json!({"step_values_wheel":true, "wheel_focused_only":true, "smooth_wheel_zoom":false}));
    let id = egui::Id::unique("sc_canvas_value");
    h.ctx.memory_mut(|m| m.surrender_focus(id));
    h.frames(3);
    let at = h.ctx.read_response(id).unwrap().rect.center();
    let before = h.app.cam;
    h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":40.0}));
    h.frames(4);
    assert_eq!(flange(&h).1, "10 mm");
    assert!(h.app.cam.distance < before.distance, "the wheel over the inactive field zooms the view");
    let at = h.ctx.read_response(id).unwrap().rect.center();
    h.step(&json!({"click":[at.x,at.y]})).unwrap();
    h.frames(3);
    h.step(&json!({"key":"ArrowUp"})).unwrap();
    h.frames(2);
    assert_eq!(flange(&h).1, "10 mm", "Up does not step the Height box");
    let cam = h.app.cam;
    h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":40.0}));
    h.frames(2);
    assert_eq!(flange(&h).1, "11 mm");
    assert_eq!(h.app.cam, cam);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    h.frames_after_preview(2);
    h.step(&json!({"click":{"handle":"dialog:Bend Radius"}})).unwrap();
    h.step(&json!({"text":"2 mm"})).unwrap();
    h.frames_after_preview(2);
    assert_eq!(flange(&h).2, "2 mm");
    assert!(h.at(&json!({"handle":"dialog:Bend Radius up"})).is_err(), "the field being edited shows no buttons");
}

/// The arrow buttons on, the wheel off: the keys step, and the wheel scrolls the panel or zooms
/// the view as over any other part, whichever of On hover and Focused only is saved.
#[test]
fn the_wheel_changes_nothing_while_its_setting_is_off() {
    for focused_only in [false, true] {
        let mut f = Field::new("20 mm");
        f.wheel_on = false;
        f.app.preferences.wheel_focused_only = focused_only;
        let over = f.rect.center();
        f.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(f.text, "21 mm", "the keys still step");
        assert!(!covers_wheel_target(&f.ctx, over));
        f.wheel(over, MouseWheelUnit::Line, -3.0);
        for _ in 0..30 {
            f.frame(vec![Event::PointerMoved(over)]);
        }
        assert_eq!(f.text, "21 mm", "focused only: {focused_only}");
        assert!(f.scrolled() > 0.0, "the panel received the wheel");

        let mut h = edge_flange(true);
        h.call("ui.prefs", json!({"step_values_wheel":false, "wheel_focused_only":focused_only, "smooth_wheel_zoom":false}));
        let id = egui::Id::unique("sc_canvas_value");
        let at = h.ctx.read_response(id).unwrap().rect.center();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        h.step(&json!({"key":"ArrowUp"})).unwrap();
        h.frames(3);
        assert_eq!(flange(&h).1, "11 mm");
        let at = h.ctx.read_response(id).unwrap().rect.center();
        let before = h.app.cam;
        h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":40.0}));
        h.frames(4);
        assert_eq!(flange(&h).1, "11 mm", "focused only: {focused_only}");
        assert!(h.app.cam.distance < before.distance, "the wheel over the focused field zooms the view");
    }
}

/// `fine_step_key` chooses the key for tenths (#37117). Shift makes tens, and Alt does where Shift
/// makes tenths; a key left without a meaning leaves the value, as Ctrl does by default.
#[test]
fn the_fine_step_key_is_a_choice() {
    use crate::prefs::FineStepKey;
    let ctrl = Modifiers { ctrl: true, command: !cfg!(target_os = "macos"), ..Modifiers::NONE };
    // From 20 mm: one Up with Alt, with Shift, with Ctrl.
    for (key, after) in [
        (FineStepKey::Alt, ["20.1 mm", "30 mm", "20 mm"]),
        (FineStepKey::Shift, ["30 mm", "20.1 mm", "20 mm"]),
        (FineStepKey::Ctrl, ["20 mm", "30 mm", "20.1 mm"]),
    ] {
        for (held, expected) in [Modifiers::ALT, Modifiers::SHIFT, ctrl].into_iter().zip(after) {
            let mut f = Field::new("20 mm");
            f.app.preferences.fine_step_key = key;
            f.frame(Vec::new());
            f.key(Key::ArrowUp, held);
            assert_eq!(f.text, expected, "{key:?} makes fine steps, {held:?} held for Up");
            let mut f = Field::hover("20 mm", true);
            f.app.preferences.fine_step_key = key;
            f.frame(Vec::new());
            let over = f.rect.center();
            f.wheel_with(over, MouseWheelUnit::Line, 1.0, held);
            assert_eq!(f.text, expected, "{key:?} makes fine steps, {held:?} held for the wheel");
        }
        let mut f = Field::new("20 mm");
        f.app.preferences.fine_step_key = key;
        f.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(f.text, "21 mm", "no key steps by one");
    }
}

/// The key's row shows on Preferences › Design, in a small window and with stepping off too; the
/// choice is saved, and a value the row doesn't offer is refused.
#[test]
fn the_fine_step_key_is_chosen_on_the_design_page() {
    use crate::prefs::FineStepKey;
    let mut h = Harness::new();
    assert_eq!(h.app.preferences.fine_step_key, FineStepKey::Alt, "Alt as before");
    h.call("ui.resize", json!({"width":900,"height":600}));
    h.call("ui.prefs", json!({"open":"Design","language":"en","step_values":false}));
    h.frames(5);
    for (target, expected) in [
        ("prefs:fine_step_key:ctrl", FineStepKey::Ctrl),
        ("prefs:fine_step_key:alt", FineStepKey::Alt),
        ("prefs:fine_step_key:shift", FineStepKey::Shift),
    ] {
        crate::prefs::reveal_preference(&mut h, target);
        h.step(&json!({"click":{"handle":target}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.preferences.fine_step_key, expected);
    }
    h.call("ui.prefs", json!({"button":"apply"}));
    let saved = h.app.prefs();
    let mut other = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    other.load_prefs(&saved);
    assert_eq!(other.preferences.fine_step_key, FineStepKey::Shift);
    assert!(crate::prefs::set(&mut h.app, &json!({"fine_step_key": "tab"})).is_err());
    assert_eq!(h.app.preferences.fine_step_key, FineStepKey::Shift);
}

/// With Ctrl as the fine key, Ctrl+wheel over the Height box in the view steps the height by a
/// tenth and the view keeps its zoom, which Ctrl+wheel off the box still changes.
#[test]
fn ctrl_and_the_wheel_step_a_value_box_and_do_not_zoom() {
    let mut h = edge_flange(true);
    h.call("ui.prefs", json!({"fine_step_key":"ctrl"}));
    h.frames(4);
    let at = h.ctx.read_response(egui::Id::unique("sc_canvas_value")).unwrap().rect.center();
    let cam = h.app.cam;
    h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":40.0,"ctrl":true}));
    h.frames(4);
    assert_eq!(flange(&h).1, "10.1 mm");
    assert_eq!(h.app.cam, cam, "the view did not zoom");
    h.call("ui.scroll", json!({"x":at.x - 300.0,"y":at.y + 150.0,"delta":40.0,"ctrl":true}));
    h.frames(4);
    assert_eq!(flange(&h).1, "10.1 mm");
    assert_ne!(h.app.cam, cam, "off the box it zooms");
}
