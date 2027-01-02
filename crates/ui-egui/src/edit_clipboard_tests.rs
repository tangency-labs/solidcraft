//! Copy and Paste from the keyboard and the context menu (#1480).

use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{
    Sel,
    doc::{FeatureKind, PlaneRef},
};

use crate::scenario::Harness;

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// A sketch on XY with a 20 × 10 rectangle (dimensioned, its corner on the origin), looked at
/// from the top, and the rectangle selected.
fn rectangle() -> (Harness, Vec<String>) {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let rect = strs(&h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap()["curves"]);
    h.app.run("sketch.constraint.coincident", json!({"a": format!("{}.start", rect[0]), "b": "origin"})).unwrap();
    h.app.run("sketch.dimension", json!({"entities": [rect[0]], "value": 20})).unwrap();
    h.app.run("sketch.dimension", json!({"entities": [rect[1]], "value": 10})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [20, 10, 0], "distance": 150}));
    let items: Vec<Value> = rect.iter().map(|id| json!({"type": "sketch_curve", "id": id})).collect();
    h.app.run("select.set", json!({ "items": items })).unwrap();
    h.frames(4);
    (h, rect)
}

/// Send the window system's clipboard event (what Ctrl+C / Ctrl+V become), with the pointer at
/// `at` (sketch coordinates) or off the viewport.
fn clipboard_event(h: &mut Harness, event: egui::Event, at: Option<[f64; 2]>) {
    match at {
        Some(p) => h.step(&json!({"move": {"sketch": p}})).unwrap(),
        None => drop(h.call("ui.move", json!({"x": 100, "y": 990}))),
    }
    h.app.synthetic.push(event);
    h.settle();
}

fn curves(h: &Harness) -> Vec<String> {
    h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().curves.iter().map(|c| c.id.clone()).collect()
}

fn start(h: &Harness, id: &str) -> Vec2 {
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let c = &sk.curves[sk.curve_index(id).unwrap()];
    sk.point(c.kind.point_ids()[0]).unwrap()
}

fn clipboard_frame(h: &mut Harness, ctx: &egui::Context, events: Vec<egui::Event>) {
    ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
        let _ = super::handle(&mut h.app, ui.ctx());
    })
    .textures_delta
    .clear();
}

/// Text highlighted in a menu or panel label is copied as text; the model is not copied (#32953).
#[test]
fn ctrl_c_with_label_text_highlighted_copies_the_text_not_the_sketch_selection() {
    let (mut h, _) = rectangle();
    let ctx = egui::Context::default();
    let at = |x: f32| egui::pos2(x, 5.0);
    let button = |x: f32, pressed: bool| egui::Event::PointerButton {
        pos: at(x),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let frame = |ctx: &egui::Context, h: &mut Harness, events: Vec<egui::Event>| {
        let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            ui.add(egui::Label::new("Highlighted text").selectable(true));
            let _ = super::handle(&mut h.app, ui.ctx());
        });
        output.textures_delta.clear();
        output.platform_output.commands
    };
    frame(&ctx, &mut h, vec![]);
    frame(&ctx, &mut h, vec![egui::Event::PointerMoved(at(1.0)), button(1.0, true)]);
    frame(&ctx, &mut h, vec![egui::Event::PointerMoved(at(80.0))]);
    frame(&ctx, &mut h, vec![button(80.0, false)]);
    assert!(ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection(), "the label text is highlighted");
    let commands = frame(&ctx, &mut h, vec![egui::Event::Copy]);
    assert!(h.app.session.sketch_clipboard.is_none(), "copying highlighted text must not copy the sketch selection");
    let copied: Vec<&str> =
        commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text.as_str()) } else { None }).collect();
    assert!(copied.iter().any(|text| !text.is_empty()), "egui copies the highlighted text: {commands:?}");
}

fn middle_button(pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos: egui::pos2(500.0, 500.0), button: egui::PointerButton::Middle, pressed, modifiers: egui::Modifiers::NONE }
}

#[test]
fn middle_button_press_and_hold_do_not_paste() {
    let (mut h, _) = rectangle();
    assert!(super::copy(&mut h.app));
    let before = curves(&h);
    let undo = h.app.session.undo.len();
    let ctx = egui::Context::default();
    clipboard_frame(&mut h, &ctx, vec![middle_button(true), egui::Event::Paste("primary selection".into())]);
    assert_eq!(curves(&h), before, "middle-button press must only navigate");
    clipboard_frame(&mut h, &ctx, vec![egui::Event::Paste("primary selection".into())]);
    assert_eq!(curves(&h), before, "holding the middle button must only navigate");
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn middle_button_release_and_single_frame_click_do_not_paste() {
    for single_frame in [false, true] {
        let (mut h, _) = rectangle();
        assert!(super::copy(&mut h.app));
        let before = curves(&h);
        let undo = h.app.session.undo.len();
        let ctx = egui::Context::default();
        let mut events = vec![middle_button(true)];
        if !single_frame {
            clipboard_frame(&mut h, &ctx, std::mem::take(&mut events));
        }
        events.extend([middle_button(false), egui::Event::Paste("primary selection".into())]);
        clipboard_frame(&mut h, &ctx, events);
        assert_eq!(curves(&h), before, "middle-button release must not paste (single frame: {single_frame})");
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

/// #24684: the web runner paints a frame on pointerup, so the browser's PRIMARY paste that
/// follows a middle click in the canvas arrives one frame after the release.
#[test]
fn paste_in_the_frame_after_a_middle_release_does_not_paste() {
    let (mut h, _) = rectangle();
    assert!(super::copy(&mut h.app));
    let before = curves(&h);
    let undo = h.app.session.undo.len();
    let ctx = egui::Context::default();
    clipboard_frame(&mut h, &ctx, vec![middle_button(true)]);
    clipboard_frame(&mut h, &ctx, vec![middle_button(false)]);
    clipboard_frame(&mut h, &ctx, vec![egui::Event::Paste("primary selection".into())]);
    assert_eq!(curves(&h), before, "a middle click in the canvas must only navigate");
    assert_eq!(h.app.session.undo.len(), undo);
    // Only that one paste is navigation's: a later paste, and Ctrl+V straight away, still paste.
    clipboard_frame(&mut h, &ctx, vec![egui::Event::Paste("keyboard clipboard".into())]);
    assert_eq!(curves(&h).len(), before.len() + 4, "the next paste works");
    clipboard_frame(&mut h, &ctx, vec![middle_button(true), middle_button(false)]);
    let command = egui::Event::ModifiersChanged(egui::Modifiers::CTRL | egui::Modifiers::COMMAND);
    clipboard_frame(&mut h, &ctx, vec![command, egui::Event::Paste("keyboard clipboard".into())]);
    assert_eq!(curves(&h).len(), before.len() + 8, "Ctrl+V right after a middle click works");
}

#[test]
fn keyboard_paste_still_works_with_and_without_middle_button() {
    for modifiers in [egui::Modifiers::CTRL | egui::Modifiers::COMMAND, egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND] {
        let (mut h, _) = rectangle();
        assert!(super::copy(&mut h.app));
        let before = curves(&h).len();
        let ctx = egui::Context::default();
        clipboard_frame(
            &mut h,
            &ctx,
            vec![middle_button(true), egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: true, repeat: false, modifiers }],
        );
        assert_eq!(curves(&h).len(), before + 4, "explicit keyboard paste works while navigating");
        clipboard_frame(&mut h, &ctx, vec![middle_button(false)]);
        // The window system's paste for Ctrl/Cmd+V arrives with the modifier held (#24684).
        clipboard_frame(&mut h, &ctx, vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Paste("keyboard clipboard".into())]);
        assert_eq!(curves(&h).len(), before + 8, "keyboard paste events work after navigation ends");
    }
}

/// The macOS menu bar's Edit menu greys what would do nothing: the sketch's selection cuts and
/// copies, Paste waits for a copy, nothing selected cuts nothing; a text field with the keyboard
/// takes them for its own selection, and pastes clipboard text.
#[test]
fn the_edit_menu_offers_what_would_act() {
    let (mut h, _) = rectangle();
    let menu = super::edit_menu(&h.app, &h.ctx);
    assert!(menu.cut && menu.copy && !menu.paste && !menu.paste_text && menu.select_all, "{menu:?}");
    assert!(super::copy(&mut h.app));
    assert!(super::edit_menu(&h.app, &h.ctx).paste, "a copy pastes");
    h.app.run("select.clear", json!({})).unwrap();
    let menu = super::edit_menu(&h.app, &h.ctx);
    assert!(!menu.cut && !menu.copy && menu.paste, "{menu:?}");

    let field = egui::Id::unique("edit menu field");
    egui::text_edit::TextEditState::default().store(&h.ctx, field);
    h.ctx.memory_mut(|m| m.request_focus(field));
    let menu = super::edit_menu(&h.app, &h.ctx);
    assert_eq!(menu, super::EditMenu { cut: false, copy: false, paste: false, paste_text: true, select_all: true }, "no text selected");
    let mut state = egui::text_edit::TextEditState::default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(3))));
    state.store(&h.ctx, field);
    let menu = super::edit_menu(&h.app, &h.ctx);
    assert!(menu.cut && menu.copy && menu.paste_text && !menu.paste, "{menu:?}");

    // A button with the keyboard (reached with Tab) takes none of them.
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("edit menu button")));
    assert_eq!(super::edit_menu(&h.app, &h.ctx), super::EditMenu::default());
}

/// An Edit menu item chosen with the mouse does what its key does, with no key press made up where
/// there is another way: Cut, Copy and Paste are egui's requests for them, Undo and Select All run
/// the design's own actions, and only a text field with the keyboard gets its Undo shortcut.
#[test]
fn an_edit_menu_item_does_what_its_key_does() {
    use super::MenuEdit;
    let (mut h, _) = rectangle();
    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    for edit in [MenuEdit::Cut, MenuEdit::Copy, MenuEdit::Paste] {
        super::menu_edit(&mut h.app, &ctx, &mut raw, edit);
    }
    let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
    out.textures_delta.clear();
    use egui::ViewportCommand::{RequestCopy, RequestCut, RequestPaste};
    let mut requests = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
    requests.retain(|c| matches!(c, RequestCut | RequestCopy | RequestPaste));
    assert_eq!(requests, vec![RequestCut, RequestCopy, RequestPaste]);

    // With the keyboard in a window of its own (a dialog moved out), they go to that window.
    let own = egui::ViewportId::from_hash_of("menu edit window");
    let mut there = egui::RawInput::default();
    there.viewports.insert(own, egui::ViewportInfo { focused: Some(true), ..Default::default() });
    super::menu_edit(&mut h.app, &ctx, &mut there, MenuEdit::Paste);
    // (egui passes on what is asked of a window only while that window is shown)
    ctx.set_embed_viewports(false);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.ctx().show_viewport_deferred(own, egui::ViewportBuilder::default(), |_, _| {});
    });
    out.textures_delta.clear();
    let asked = |id| out.viewport_output.get(&id).is_some_and(|v| v.commands.contains(&RequestPaste));
    assert_eq!((asked(own), asked(egui::ViewportId::ROOT)), (true, false));

    let done = h.app.session.undo.len();
    super::menu_edit(&mut h.app, &ctx, &mut raw, MenuEdit::Undo);
    assert_eq!(h.app.session.undo.len(), done - 1, "the design's undo runs");
    super::menu_edit(&mut h.app, &ctx, &mut raw, MenuEdit::Redo);
    assert_eq!(h.app.session.undo.len(), done, "and its redo");
    h.app.run("select.clear", json!({})).unwrap();
    super::menu_edit(&mut h.app, &ctx, &mut raw, MenuEdit::SelectAll);
    assert!(!h.app.session.selection.is_empty(), "Select All selects");
    assert!(raw.events.is_empty(), "no key press is made up: {:?}", raw.events);

    let field = egui::Id::unique("menu edit field");
    egui::text_edit::TextEditState::default().store(&ctx, field);
    ctx.memory_mut(|m| m.request_focus(field));
    super::menu_edit(&mut h.app, &ctx, &mut raw, MenuEdit::Undo);
    assert_eq!(h.app.session.undo.len(), done, "the design is not undone");
    let undo_key = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Z, modifiers, .. } if modifiers.command && !modifiers.shift);
    assert!(raw.events.len() == 2 && raw.events.iter().all(undo_key), "the text field's own Undo: {:?}", raw.events);
}

#[test]
fn ctrl_c_ctrl_v_pastes_the_sketch_selection_at_the_cursor_selected_in_one_undo_step() {
    let (mut h, rect) = rectangle();
    let before = curves(&h);
    let undo = h.app.session.undo.len();
    clipboard_event(&mut h, egui::Event::Copy, Some([10.0, 5.0]));
    assert!(h.app.session.sketch_clipboard.is_some(), "{:?}", h.app.status);
    // The window system only sends Paste while its clipboard holds text: a copy leaves some.
    h.call("ui.inspect", json!({}));
    clipboard_event(&mut h, egui::Event::Paste("x".into()), Some([60.0, 40.0]));
    let after = curves(&h);
    assert_eq!(after.len(), before.len() + 4, "{:?}", h.app.status);
    let pasted: Vec<String> = after.iter().filter(|c| !before.contains(c)).cloned().collect();
    // Centred at the cursor: the rectangle (centre 10, 5) goes to (60, 40), give or take the snap.
    let corner = start(&h, &pasted[0]);
    assert!(corner.dist(Vec2::new(50.0, 35.0)) < 1.0, "{corner:?}");
    // The originals stay put, with their constraints.
    assert!(start(&h, &rect[0]).dist(Vec2::ZERO) < 1e-9);
    // Selected, ready to move.
    let selected: Vec<String> =
        h.app.session.selection.iter().filter_map(|s| if let Sel::SketchCurve { id, .. } = s { Some(id.clone()) } else { None }).collect();
    assert_eq!(selected, pasted);
    // One undo step.
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    assert_eq!(curves(&h), before);
}

#[test]
fn copy_leaves_text_on_the_system_clipboard_so_paste_can_follow() {
    let (mut h, _) = rectangle();
    h.step(&json!({"move": {"sketch": [10, 5]}})).unwrap();
    h.app.synthetic.push(egui::Event::Copy);
    let mut copied = Vec::new();
    for _ in 0..6 {
        h.frame();
        copied.extend(h.output.commands.iter().filter_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        }));
    }
    assert!(copied.iter().any(|t| t.starts_with("SolidCraft sketch geometry")), "{copied:?}");
}

#[test]
fn paste_away_from_the_viewport_offsets_from_the_original_and_cmd_keys_work_too() {
    let (mut h, rect) = rectangle();
    let before = curves(&h);
    // Ctrl+C / Ctrl+V as key presses (as the control channel and some platforms send them).
    h.step(&json!({"move": {"sketch": [10, 5]}})).unwrap();
    h.step(&json!({"key": "C", "cmd": true})).unwrap();
    h.call("ui.move", json!({"x": 100, "y": 990}));
    h.step(&json!({"key": "V", "cmd": true})).unwrap();
    let pasted: Vec<String> = curves(&h).into_iter().filter(|c| !before.contains(c)).collect();
    assert_eq!(pasted.len(), 4, "{:?}", h.app.status);
    // 20 mm wide: a 2 mm step down and to the right.
    let d = start(&h, &pasted[0]) - start(&h, &rect[0]);
    assert!(d.dist(Vec2::new(2.0, -2.0)) < 1e-6, "{d:?}");
}

#[test]
fn the_context_menu_copies_and_pastes_sketch_geometry_at_the_click() {
    let (mut h, rect) = rectangle();
    let before = curves(&h);
    h.step(&json!({"click": {"sketch": [10, 0]}, "button": "right"})).unwrap();
    let menu = h.call("ui.menu", json!({}));
    let labels: Vec<&str> = menu["result"]["items"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str()).collect();
    assert!(labels.contains(&"Copy") && labels.contains(&"Paste"), "{labels:?}");
    h.call("ui.menuPick", json!({"item": "Copy"}));
    assert!(h.app.session.sketch_clipboard.is_some());
    h.step(&json!({"click": {"sketch": [70, 30]}, "button": "right"})).unwrap();
    h.call("ui.menuPick", json!({"item": "Paste"}));
    h.frames(3);
    let pasted: Vec<String> = curves(&h).into_iter().filter(|c| !before.contains(c)).collect();
    assert!(!pasted.is_empty(), "{:?}", h.app.status);
    // Whatever the right-click selected was copied, and its copy is centred on the click.
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let pts: Vec<Vec2> = pasted.iter().flat_map(|c| sk.curves[sk.curve_index(c).unwrap()].kind.point_ids()).map(|i| sk.point(i).unwrap()).collect();
    let (lo, hi) = pts.iter().fold((Vec2::new(1e9, 1e9), Vec2::new(-1e9, -1e9)), |(lo, hi), p| {
        (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
    });
    assert!(((lo + hi) * 0.5).dist(Vec2::new(70.0, 30.0)) < 1.0, "{lo:?} {hi:?}");
    assert!(start(&h, &rect[0]).dist(Vec2::ZERO) < 1e-9);
}

#[test]
fn ctrl_c_ctrl_v_outside_a_sketch_copies_and_pastes_timeline_features() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.frames(3);
    let id = h.app.session.doc.features[0].id;
    h.app.run("select.set", json!({"items": [{"type": "feature", "id": id}]})).unwrap();
    h.frames(2);
    clipboard_event(&mut h, egui::Event::Copy, None);
    clipboard_event(&mut h, egui::Event::Paste("x".into()), None);
    assert_eq!(h.app.session.doc.features.len(), 2, "{:?}", h.app.status);
}

#[test]
fn completed_sketch_copies_and_pastes_into_a_new_design() {
    let (mut h, _) = rectangle();
    h.app.run("sketch.finish", json!({})).unwrap();
    let id = h.app.session.doc.features[0].id;
    select(&mut h.app, json!({"type": "feature", "id": id}));
    clipboard_event(&mut h, egui::Event::Copy, None);
    crate::documents::new_tab(&mut h.app);
    clipboard_event(&mut h, egui::Event::Paste("SolidCraft features".into()), None);
    assert_eq!(h.app.session.doc.features.len(), 1, "{:?}", h.app.status);
    let copied = &h.app.session.doc.features[0];
    let sketch = h.app.session.doc.sketch(copied.id).unwrap();
    assert_eq!(sketch.curves.len(), 4);
    assert!(h.app.session.model.result(copied.id).unwrap().error.is_none());
}

/// Sketch geometry copied in a sketch pastes into a sketch of another design (tab) with Ctrl+V,
/// at the copied sketch coordinates whatever the cursor (#21646), with its constraints and
/// dimensions, in one undo step; the context menu offers it there too. A copy made since in that
/// design is what pastes back in the first (#9258).
#[test]
fn sketch_geometry_copies_into_a_sketch_of_another_design() {
    let (mut h, _) = rectangle();
    clipboard_event(&mut h, egui::Event::Copy, Some([10.0, 5.0]));
    crate::documents::new_tab(&mut h.app);
    assert!(!super::can_paste(&h.app), "outside a sketch, sketch geometry has nowhere to go");
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [20, 10, 0], "distance": 150}));
    h.frames(4);
    assert!(super::can_paste(&h.app));
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    assert!(menu.iter().any(|i| i.id == "ui.paste" && i.enabled), "the sketch menu's Paste is on");
    let undo = h.app.session.undo.len();
    clipboard_event(&mut h, egui::Event::Paste("SolidCraft sketch geometry".into()), Some([60.0, 40.0]));
    let pasted = curves(&h);
    assert_eq!(pasted.len(), 4, "{:?}", h.app.status);
    // Where it was in the copied sketch, its corner on the origin, not at the cursor (#21646).
    let corner = start(&h, &pasted[0]);
    assert!(corner.dist(Vec2::ZERO) < 1e-6, "{corner:?}");
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.constraints.iter().filter(|c| c.param.is_some()).count(), 2, "both dimensions came along");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    // A copy in this design is now the last: the first design pastes it.
    let items: Vec<Value> = pasted.iter().take(1).map(|id| json!({"type": "sketch_curve", "id": id})).collect();
    h.app.run("select.set", json!({ "items": items })).unwrap();
    assert!(super::copy(&mut h.app));
    crate::documents::switch(&mut h.app, 0);
    let before = curves(&h).len();
    assert!(super::paste(&mut h.app, None), "{:?}", h.app.status);
    assert_eq!(curves(&h).len(), before + 1, "the one line copied last, not the rectangle copied here before");
}

#[test]
fn copied_sketch_survives_source_close_and_pastes_from_a_sketch_group_menu() {
    use crate::context_menu::{Target, items, run_item};
    let (mut h, _) = rectangle();
    h.app.run("sketch.finish", json!({})).unwrap();
    select(&mut h.app, json!({"type":"feature","id":1}));
    assert!(super::copy(&mut h.app));
    crate::documents::new_tab(&mut h.app);
    crate::documents::close(&mut h.app, 0, true);
    assert!(super::can_paste(&h.app) && super::pasting_features(&h.app));
    assert!(!super::pasting_bodies(&h.app) && !super::pasting_components(&h.app));
    let group = ObjectId::from_json(&h.app.run("browser.group", json!({"folder":"sketches","name":"Copied"})).unwrap()["group"]).unwrap();
    let item = items(&h.app, &Target::Group { id: group, scope: "c0".into() }).into_iter().find(|i| i.id == "ui.paste").unwrap();
    assert!(item.enabled);
    run_item(&mut h.app, &item, egui::Pos2::ZERO);
    let id = h.app.session.doc.find_feature("Sketch1").unwrap().id;
    assert_eq!(h.app.session.doc.sketch(id).unwrap().curves.len(), 4);
    assert!(h.app.session.doc.browser_groups.iter().any(|g| g.id == group && g.has_item(&id.to_string())));
    // A later copy in this design replaces the cross-design snapshot everywhere.
    select(&mut h.app, json!({"type":"feature","id":id}));
    assert!(super::copy(&mut h.app));
    assert!(super::paste(&mut h.app, None));
    assert!(h.app.session.doc.find_feature("Sketch1 (2)").is_some());
}

#[test]
fn ctrl_x_cuts_the_sketch_selection_and_ctrl_v_brings_it_back() {
    let (mut h, rect) = rectangle();
    let before = curves(&h);
    clipboard_event(&mut h, egui::Event::Cut, Some([10.0, 5.0]));
    let left = curves(&h);
    assert!(rect.iter().all(|c| !left.contains(c)), "{:?}", h.app.status);
    assert!(h.app.session.sketch_clipboard.is_some());
    clipboard_event(&mut h, egui::Event::Paste("x".into()), Some([10.0, 5.0]));
    assert_eq!(curves(&h).len(), before.len(), "{:?}", h.app.status);
    // The context menu offers Cut too.
    h.step(&json!({"click": {"sketch": [10, 0]}, "button": "right"})).unwrap();
    let menu = h.call("ui.menu", json!({}));
    let labels: Vec<&str> = menu["result"]["items"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str()).collect();
    assert!(labels.contains(&"Cut"), "{labels:?}");
}

/// The rectangle copied, a second sketch on XY started in the same design and looked at from the
/// top: what a paste into another sketch starts from (#21646).
fn copied_into_a_second_sketch() -> Harness {
    let (mut h, _) = rectangle();
    clipboard_event(&mut h, egui::Event::Copy, Some([10.0, 5.0]));
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [20, 10, 0], "distance": 150}));
    h.frames(4);
    assert!(curves(&h).is_empty());
    h
}

/// Ctrl+V into another sketch of the same design pastes where the geometry was in the sketch it
/// was copied from, not at the cursor, which has nothing to do with that sketch (#21646).
#[test]
fn ctrl_v_into_another_sketch_pastes_at_the_copied_coordinates() {
    let mut h = copied_into_a_second_sketch();
    clipboard_event(&mut h, egui::Event::Paste("SolidCraft sketch geometry".into()), Some([60.0, 40.0]));
    let pasted = curves(&h);
    assert_eq!(pasted.len(), 4, "{:?}", h.app.status);
    let corner = start(&h, &pasted[0]);
    assert!(corner.dist(Vec2::ZERO) < 1e-6, "{corner:?}");
}

/// A menu's Paste in another sketch still goes to the point the menu was opened: picking the
/// place is what the right-click is for (#21646).
#[test]
fn the_context_menu_pastes_into_another_sketch_at_the_click() {
    let mut h = copied_into_a_second_sketch();
    h.step(&json!({"click": {"sketch": [70, 30]}, "button": "right"})).unwrap();
    h.call("ui.menuPick", json!({"item": "Paste"}));
    h.frames(3);
    let pasted = curves(&h);
    assert_eq!(pasted.len(), 4, "{:?}", h.app.status);
    // The rectangle (centre 10, 5) centred on the click.
    let corner = start(&h, &pasted[0]);
    assert!(corner.dist(Vec2::new(60.0, 25.0)) < 1.0, "{corner:?}");
}

/// Paste in Place (Ctrl+Shift+V, or the sketch menu) pastes at the copied coordinates in the
/// sketch the geometry was copied from too, neither at the cursor nor offset (#21646).
#[test]
fn paste_in_place_pastes_at_the_copied_coordinates_in_the_same_sketch() {
    let (mut h, rect) = rectangle();
    let before = curves(&h);
    h.step(&json!({"move": {"sketch": [10, 5]}})).unwrap();
    h.step(&json!({"key": "C", "cmd": true})).unwrap();
    h.step(&json!({"move": {"sketch": [60, 40]}})).unwrap();
    h.step(&json!({"key": "V", "cmd": true, "shift": true})).unwrap();
    let pasted: Vec<String> = curves(&h).into_iter().filter(|c| !before.contains(c)).collect();
    assert_eq!(pasted.len(), 4, "{:?}", h.app.status);
    assert!(start(&h, &pasted[0]).dist(start(&h, &rect[0])) < 1e-6, "{:?}", start(&h, &pasted[0]));
    // The sketch menu offers it too, beside Paste.
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
    let item = menu.into_iter().find(|i| i.id == "ui.pasteInPlace").expect("Paste in Place in the sketch menu");
    assert!(item.enabled);
    let had = curves(&h).len();
    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::new(500.0, 500.0));
    let again: Vec<String> = curves(&h).into_iter().skip(had).collect();
    assert_eq!(again.len(), 4, "{:?}", h.app.status);
    assert!(start(&h, &again[0]).dist(start(&h, &rect[0])) < 1e-6, "{:?}", start(&h, &again[0]));
}

struct ContributionPart(std::path::PathBuf);
impl ContributionPart {
    fn new() -> Self {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        Self(std::env::temp_dir().join(format!("solidcraft-linked-clipboard-{}-{stamp}.solidcraft", std::process::id())))
    }
}
impl Drop for ContributionPart {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn contribution_saved_part(file: &ContributionPart) -> crate::SolveApp {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("solid.box", json!({"length":20,"width":10,"height":5,"body_name":"Plate"})).unwrap();
    app.run("file.save", json!({"path":file.0.to_string_lossy()})).unwrap();
    app.tree.picked_components = vec![0];
    app
}

#[test]
fn contribution_linked_design_clipboard_crosses_tabs_reuses_links_and_undoes_once() {
    let file = ContributionPart::new();
    let mut app = contribution_saved_part(&file);
    assert!(super::copy(&mut app));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(super::can_paste(&app));
    for n in 1..=2 {
        assert!(super::paste(&mut app, None), "{:?}", app.status);
        assert_eq!(app.session.doc.components.len(), 1);
        assert_eq!(app.session.doc.links.len(), 1);
        assert_eq!(app.session.doc.features.len(), 1);
        assert_eq!(app.session.doc.occurrences.len(), n);
        assert_eq!(app.session.undo.len(), n);
        assert!(app.session.doc.occurrences.iter().all(|o| !o.grounded));
        assert!(crate::dialogs_move::moving(&app).is_some(), "Move/Copy opens on the pasted component");
    }
    crate::dialogs::cancel(&mut app);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.session.doc.occurrences.len(), 1);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.doc.links.is_empty());
    assert!(app.session.doc.components.is_empty());
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(app.session.doc.links.len(), 1);
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.session.doc.features.len(), 1, "the source is untouched");
}

#[test]
fn contribution_move_copy_of_a_pasted_component_stays_with_its_document() {
    let file = ContributionPart::new();
    let mut app = contribution_saved_part(&file);
    assert!(super::copy(&mut app));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(super::paste(&mut app, None));
    let path = crate::dialogs_move::moving(&app).expect("Move/Copy opens on the pasted component");
    crate::documents::switch(&mut app, 0);
    assert!(crate::dialogs_move::moving(&app).is_none(), "the other design shows no Move/Copy of it");
    assert!(app.session.doc.occurrences.is_empty());
    crate::documents::switch(&mut app, 1);
    assert!(app.session.doc.occurrences.iter().any(|o| path.last() == Some(&o.id)));
    assert!(app.session.pending_moves.is_empty(), "nothing moves before OK");
    if app.preferences.keep_work_on_tab_switch {
        assert_eq!(crate::dialogs_move::moving(&app), Some(path));
    }
}

#[test]
fn contribution_linked_paste_uses_the_pointer_and_a_numeric_move() {
    use cad_values::Vec3;
    let file = ContributionPart::new();
    let mut h = crate::scenario::Harness::new();
    *h.app = contribution_saved_part(&file);
    assert!(super::copy(&mut h.app));
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    h.app.run("solid.box", json!({"length":80,"width":50,"height":8,"body_name":"Destination"})).unwrap();
    h.app.fit_view();
    h.frames(3);
    let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let pointed = Vec3::new(40., 25., 8.);
    let at = projection.to_screen(pointed).unwrap();
    let undo = h.app.session.undo.len();
    assert!(super::paste(&mut h.app, Some(at)));
    h.frames(3);
    let path = crate::dialogs_move::moving(&h.app).expect("Move/Copy opens on the pasted component");
    let initial = solidcraft_engine::doc::apply_point(&h.app.session.occurrence_placement(&path).unwrap().world, Vec3::ZERO);
    assert!((initial - pointed).len() < 1e-5, "{initial:?}");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let camera = h.app.cam;
    if let Some(crate::dialogs::Kind::Move { x, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *x = "12 mm".into();
    }
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let moved = solidcraft_engine::doc::apply_point(&h.app.session.occurrence_placement(&path).unwrap().world, Vec3::ZERO);
    assert!((moved.x - initial.x - 12.).abs() < 1e-5, "numeric move must retain the pasted occurrence: {initial:?} -> {moved:?}");
    assert!(h.app.session.pending_moves.is_empty(), "Capture All Positions is ticked at first");
    assert_eq!(h.app.cam, camera, "numeric editing does not move the camera");
    for _ in 0..3 {
        if h.app.session.doc.links.is_empty() {
            break;
        }
        h.app.run("edit.undo", json!({})).unwrap();
    }
    h.frames(3);
    assert!(h.app.session.doc.links.is_empty(), "undo takes back the move and then the paste");
    crate::documents::switch(&mut h.app, 0);
    assert_eq!(h.app.session.doc.features.len(), 1, "source geometry stays untouched");
}

#[test]
fn contribution_paste_pointer_uses_parent_coordinates_and_safe_fallbacks() {
    use cad_values::Vec3;
    use solidcraft_engine::doc;
    let mut h = crate::scenario::Harness::new();
    let parent = h.app.run("component.create", json!({"name":"Parent","grounded":false})).unwrap();
    h.app
        .run("occurrence.move", json!({"occurrence":parent["occurrence"],"translate":[20,30,10],"axis":[1,0,0],"angle":"45 deg","capture":true}))
        .unwrap();
    h.frames(3);
    let path = vec![parent["occurrence"].as_u64().unwrap()];
    h.app.run("component.activate", json!({"component":parent["component"],"occurrence":parent["occurrence"],"path":path})).unwrap();
    let (actual, zero) = super::paste_placement(&h.app, None);
    assert_eq!(actual, path);
    assert_eq!(zero, [0.; 3]);
    assert_eq!(super::paste_placement(&h.app, Some(egui::pos2(-100., -100.))).1, [0.; 3]);
    let frame = h.app.session.occurrence_placement(&path).unwrap().world;
    let target = doc::apply_point(&frame, Vec3::new(5., 7., 0.));
    h.app.cam.target = target;
    h.app.cam.distance = 100.;
    h.frames(2);
    let projection = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let at = projection.to_screen(target).unwrap();
    let (_, local) = super::paste_placement(&h.app, Some(at));
    assert!((Vec3::new(local[0], local[1], local[2]) - Vec3::new(5., 7., 0.)).len() < 1e-5, "{local:?}");
}

#[test]
fn contribution_linked_clipboard_refuses_unsaved_dirty_self_and_missing_sources() {
    let file = ContributionPart::new();
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    assert!(!super::copy_design(&mut app));
    app = contribution_saved_part(&file);
    assert!(super::copy_design(&mut app));
    assert!(!super::can_paste(&app), "Paste is off in the design copied: it can't go into itself");
    let doc = app.session.doc.clone();
    assert!(!super::paste(&mut app, None));
    assert_eq!(app.session.doc, doc);
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[30,0,0]})).unwrap();
    assert!(!super::copy_design(&mut app));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    std::fs::remove_file(&file.0).unwrap();
    assert!(!super::paste(&mut app, None));
    assert!(app.session.doc.features.is_empty());
    assert!(app.session.undo.is_empty());
}

#[test]
fn contribution_feature_copy_replaces_the_linked_design_clipboard() {
    let file = ContributionPart::new();
    let mut app = contribution_saved_part(&file);
    assert!(super::copy(&mut app));
    app.tree.picked_components.clear();
    app.session.selection = vec![Sel::Feature { id: app.session.doc.features[0].id }];
    assert!(super::copy(&mut app));
    assert!(app.linked_design_clipboard.is_none());
    assert!(!app.session.clipboard.is_empty());
}

#[test]
fn contribution_native_copy_paste_events_insert_the_saved_design_in_another_tab() {
    let file = ContributionPart::new();
    let mut h = Harness::new();
    *h.app = contribution_saved_part(&file);
    h.frames(3);
    clipboard_event(&mut h, egui::Event::Copy, None);
    assert!(h.app.linked_design_clipboard.is_some());
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    clipboard_event(&mut h, egui::Event::Paste("SolidCraft linked design".into()), None);
    assert_eq!(h.app.session.doc.links.len(), 1, "{:?}", h.app.status);
    assert_eq!(h.app.session.undo.len(), 1);
}

/// A copy that fails (here, with nothing selected) leaves the clipboard empty: Paste is off, and
/// what was copied before is not pasted.
#[test]
fn a_failed_copy_empties_the_clipboard() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    app.run("select.set", json!({"items": [{"type": "body", "name": "Cube"}]})).unwrap();
    assert!(super::copy(&mut app));
    assert!(super::can_paste(&app));
    app.run("select.clear", json!({})).unwrap();
    assert!(!super::copy(&mut app));
    assert!(app.copied_bodies.is_empty());
    assert!(!super::can_paste(&app), "nothing is left to paste");
    assert!(!super::paste(&mut app, None));
    assert_eq!(app.session.model.state().bodies.len(), 1);
}

/// Cut on a body only marks it; Paste moves it into the active component (where it is), and the
/// clipboard empties. Esc before that leaves it where it was; a locked body is not cut.
#[test]
fn a_cut_body_moves_into_the_component_it_is_pasted_in() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    let part = app.run("component.create", json!({"name":"Part","activate":false})).unwrap()["component"].as_u64().unwrap();
    let owner = |app: &crate::SolveApp| {
        let state = app.session.model.state();
        app.session.doc.model_body_component(state.body("Cube").unwrap())
    };
    app.run("select.set", json!({"items": [{"type": "body", "name": "Cube"}]})).unwrap();
    assert!(super::can_cut(&app));
    assert!(super::cut(&mut app));
    assert_eq!(owner(&app), 0, "a cut body stays until it is pasted");
    super::drop_cut(&mut app);
    assert!(!super::can_paste(&app), "Esc left it where it was");
    app.run("select.set", json!({"items": [{"type": "body", "name": "Cube"}]})).unwrap();
    assert!(super::cut(&mut app));
    app.run("component.activate", json!({"component": part})).unwrap();
    assert!(super::paste(&mut app, None));
    assert_eq!(owner(&app), part);
    assert_eq!(app.session.model.state().bodies.len(), 1, "moved, not copied");
    assert!(app.cut.is_empty() && !super::can_paste(&app));
    app.session.visibility.locked_bodies.push("Cube".into());
    app.run("select.set", json!({"items": [{"type": "body", "name": "Cube"}]})).unwrap();
    assert!(!super::can_cut(&app) && !super::cut(&mut app), "a locked body stays");
}

/// A component placed once cuts and pastes into another component, where it is; it never pastes
/// into itself, and an instance (a component placed more than once) isn't cut.
#[test]
fn a_cut_component_moves_into_the_component_it_is_pasted_in() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let made = |app: &mut crate::SolveApp, name: &str| {
        let out = app.run("component.create", json!({"name": name, "activate": false})).unwrap();
        (out["component"].as_u64().unwrap(), out["occurrence"].as_u64().unwrap())
    };
    let (part, part_at) = made(&mut app, "Part");
    let (holder, holder_at) = made(&mut app, "Holder");
    app.run("select.set", json!({"items": [{"type": "occurrence", "path": [part_at]}]})).unwrap();
    assert!(super::can_cut(&app));
    assert!(super::cut(&mut app));
    assert!(!super::can_paste_into(&app, part), "not into itself");
    assert!(super::can_paste_into(&app, holder));
    assert!(super::paste_into(&mut app, None, false, Some((holder, vec![holder_at]))));
    assert_eq!(app.session.doc.occurrences.iter().find(|o| o.id == part_at).unwrap().parent, holder);
    assert_eq!(app.session.selection, vec![solidcraft_engine::Sel::Occurrence { path: vec![holder_at, part_at] }]);
    assert!(!crate::browser::is_open(&app, &format!("o:{holder_at}/{part_at}"), true), "it arrives folded");
    assert!(app.cut.is_empty() && !super::can_paste(&app));
    app.run("occurrence.copy", json!({"component": holder})).unwrap();
    app.run("select.set", json!({"items": [{"type": "occurrence", "path": [holder_at]}]})).unwrap();
    assert!(!super::can_cut(&app) && !super::cut(&mut app), "an instance isn't cut");
}

/// Features and the body they made, selected together, are cut together: the body is left out of
/// the cut set (it moves with the features, never on its own) and Paste moves the lot in one undo
/// step.
#[test]
fn cut_features_and_their_body_move_in_one_step() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch": "S", "distance": 5, "body_name": "Block"})).unwrap();
    let part = app.run("component.create", json!({"name": "Part", "activate": false})).unwrap()["component"].as_u64().unwrap();
    let ids: Vec<u64> = ["S", "Extrude1"].iter().map(|n| app.session.doc.find_feature(n).unwrap().id).collect();
    let items: Vec<Sel> = ids.iter().map(|id| Sel::Feature { id: *id }).chain([Sel::Body { name: "Block".into() }]).collect();
    app.run("select.set", json!({ "items": items })).unwrap();
    assert!(super::can_cut(&app) && super::cut(&mut app));
    assert!(app.session.selection.is_empty(), "the cut set is what is marked, not the selection that chose it");
    assert_eq!(app.cut.features, ids);
    assert!(app.cut.bodies.is_empty(), "the body moves with the features that made it, not on its own");
    assert!(!super::body_is_cut(&app, "Block"), "and is not marked as cut");
    app.run("component.activate", json!({"component": part})).unwrap();
    let steps = app.session.undo.len();
    assert!(super::paste(&mut app, None));
    assert!(ids.iter().all(|id| app.session.doc.feature(*id).is_some_and(|f| f.component == part)));
    assert_eq!(app.session.undo.len(), steps + 1);
    assert!(app.cut.is_empty() && !super::can_paste(&app));
}

/// A component takes what it holds: marking it leaves its features and bodies unmarked, so they
/// are not outlined and the user need not select them.
#[test]
fn a_cut_component_leaves_what_it_holds_unmarked() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    let made = app.run("component.create", json!({"name": "Part"})).unwrap();
    let (part, at) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Inner", "name": "InnerBox"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    app.run("component.create", json!({"name": "Holder", "activate": false})).unwrap();
    let inner = app.session.doc.find_feature("InnerBox").unwrap().id;
    app.run("select.set", json!({"items": [Sel::Occurrence { path: vec![at] }, Sel::Feature { id: inner }, Sel::Body { name: "Inner".into() }]}))
        .unwrap();
    assert!(super::cut(&mut app));
    assert_eq!(app.cut.placements, vec![vec![at]]);
    assert!(app.cut.features.is_empty() && app.cut.bodies.is_empty());
    assert!(!super::body_is_cut(&app, "Inner"));
    let _ = part;
}

/// A paste that can't be done says so and keeps the cut, to paste somewhere else.
#[test]
fn a_cut_that_cannot_move_stays_cut() {
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "S1"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch": "S1", "distance": 10, "body_name": "Block"})).unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "S2"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [10, 10]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch": "S2", "distance": 4, "operation": "cut", "name": "Cut1"})).unwrap();
    let part = app.run("component.create", json!({"name": "Part", "activate": false})).unwrap()["component"].as_u64().unwrap();
    let ids: Vec<u64> = ["S2", "Cut1"].iter().map(|n| app.session.doc.find_feature(n).unwrap().id).collect();
    app.run("select.set", json!({"items": ids.iter().map(|id| Sel::Feature { id: *id }).collect::<Vec<_>>()})).unwrap();
    assert!(super::cut(&mut app));
    app.run("component.activate", json!({"component": part})).unwrap();
    let before = app.session.doc.to_json();
    assert!(!super::paste(&mut app, None), "the cut would be left without its body");
    assert_eq!(app.session.doc.to_json(), before);
    assert_eq!(app.cut.features, ids, "the cut is kept");
}

/// A copied body pastes into a component's Bodies folder from the folder's menu: the copy goes
/// into that component. With nothing copied, the folder's Paste is off.
#[test]
fn a_copied_body_pastes_into_a_bodies_folder() {
    use crate::context_menu::{Target, items, run_item};
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    let out = app.run("component.create", json!({"name":"Part","activate":false})).unwrap();
    let (part, at) = (out["component"].as_u64().unwrap(), out["occurrence"].as_u64().unwrap());
    let folder = Target::Folder { component: part, folder: "bodies".into(), scope: format!("o:{at}") };
    let paste = |app: &crate::SolveApp| items(app, &folder).into_iter().find(|i| i.id == "ui.paste").unwrap();
    assert!(!paste(&app).enabled, "nothing copied yet");
    app.run("select.set", json!({"items": [{"type": "body", "name": "Cube"}]})).unwrap();
    assert!(super::copy(&mut app));
    let item = paste(&app);
    assert!(item.enabled);
    run_item(&mut app, &item, egui::Pos2::ZERO);
    let state = app.session.model.state();
    let copy = state.body("Cube (2)").expect("the copy");
    assert_eq!(app.session.doc.model_body_component(copy), part);
}

/// A copied sketch pastes into a component's Sketches folder from the folder's menu: the copy,
/// named after it, goes into that component.
#[test]
fn a_copied_sketch_pastes_into_a_sketches_folder() {
    use crate::context_menu::{Target, items, run_item};
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
    app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let out = app.run("component.create", json!({"name":"Part","activate":false})).unwrap();
    let (part, at) = (out["component"].as_u64().unwrap(), out["occurrence"].as_u64().unwrap());
    let folder = Target::Folder { component: part, folder: "sketches".into(), scope: format!("o:{at}") };
    let paste = |app: &crate::SolveApp| items(app, &folder).into_iter().find(|i| i.id == "ui.paste").unwrap();
    let id = app.session.doc.find_feature("S").unwrap().id;
    app.run("select.set", json!({"items": [{"type": "feature", "id": id}]})).unwrap();
    assert!(super::copy(&mut app));
    let item = paste(&app);
    assert!(item.enabled);
    run_item(&mut app, &item, egui::Pos2::ZERO);
    let copy = app.session.doc.find_feature("S (2)").expect("the copy");
    assert_eq!(copy.component, part);
}

fn plain_app() -> crate::SolveApp {
    crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default())
}

fn select(app: &mut crate::SolveApp, item: Value) {
    app.run("select.set", json!({"items": [item]})).unwrap();
}

/// A session named `name` with a 2 mm cube "Cube", raised 10 mm.
fn design_with_cube(name: &str) -> solidcraft_engine::Session {
    let mut s = solidcraft_engine_app::session();
    s.doc_mut().name = name.into();
    s.execute("solid.box", &json!({"length":2,"width":2,"height":2,"body_name":"Cube","translate":[0,0,10]})).unwrap();
    s
}

/// Bodies copied in one design paste into another (tab) as imported bodies, where they were in
/// the world, numbered when the name is taken there; their own design still pastes them as
/// copies with history when it is back.
#[test]
fn copied_bodies_paste_into_another_design_as_imported_bodies() {
    let mut app = crate::SolveApp::new(design_with_cube("Bracket"), crate::Services::default());
    let was = crate::open_meshing::session_world(&app.session).body("Cube").unwrap().mesh().bounds();
    select(&mut app, json!({"type": "body", "name": "Cube"}));
    assert!(super::copy(&mut app));
    crate::documents::open_tab(&mut app, design_with_cube("Frame")).unwrap();
    assert!(super::can_paste(&app) && super::pasting_bodies(&app));
    assert!(super::paste(&mut app, None));
    let is = crate::open_meshing::session_world(&app.session).body("Cube (2)").unwrap().mesh().bounds();
    assert!(was.min.dist(is.min) < 1e-6 && was.max.dist(is.max) < 1e-6, "{was:?} vs {is:?}");
    let feature = app.session.doc.find_feature("Import1").expect("one Import feature");
    assert!(matches!(feature.kind, solidcraft_engine::doc::FeatureKind::Import { .. }));
    assert!(app.session.selection.contains(&Sel::Body { name: "Cube (2)".into() }));
    crate::documents::switch(&mut app, 0);
    assert!(super::paste(&mut app, None));
    assert!(app.session.doc.find_feature("Import1").is_none(), "its own design pastes a copy with history");
    assert!(app.session.model.state().body("Cube (2)").is_some());
}

/// The last copy in any design is what pastes: a copy in another tab replaces this tab's own.
#[test]
fn the_last_copy_in_any_design_is_what_pastes() {
    let mut app = crate::SolveApp::new(design_with_cube("Bracket"), crate::Services::default());
    select(&mut app, json!({"type": "body", "name": "Cube"}));
    assert!(super::copy(&mut app));
    let mut frame = solidcraft_engine_app::session();
    frame.doc_mut().name = "Frame".into();
    frame.execute("solid.box", &json!({"length":1,"width":1,"height":1,"body_name":"Pin"})).unwrap();
    crate::documents::open_tab(&mut app, frame).unwrap();
    select(&mut app, json!({"type": "body", "name": "Pin"}));
    assert!(super::copy(&mut app));
    crate::documents::switch(&mut app, 0);
    assert!(app.copied_bodies.is_empty(), "Bracket's own copy is stale");
    assert!(super::paste(&mut app, None));
    assert!(app.session.model.state().body("Pin").is_some(), "Frame's body pasted");
    assert!(app.session.model.state().body("Cube (2)").is_none());
    // A copy that fails anywhere leaves nothing for any design.
    app.run("select.clear", json!({})).unwrap();
    assert!(!super::copy(&mut app));
    crate::documents::switch(&mut app, 1);
    assert!(!super::can_paste(&app));
}

/// Bodies cut in one design paste into another as copies: the originals stay. Esc on the cut
/// leaves nothing to paste anywhere.
#[test]
fn bodies_cut_in_another_design_paste_as_copies() {
    let mut app = crate::SolveApp::new(design_with_cube("Bracket"), crate::Services::default());
    select(&mut app, json!({"type": "body", "name": "Cube"}));
    assert!(super::cut(&mut app));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(super::paste(&mut app, None));
    assert!(app.session.model.state().body("Cube").is_some());
    crate::documents::switch(&mut app, 0);
    assert!(app.session.model.state().body("Cube").is_some(), "the original stays");
    super::drop_cut(&mut app);
    crate::documents::switch(&mut app, 1);
    assert!(!super::can_paste(&app), "Esc left nothing to paste");
}

/// A body and a component cut together both arrive in another design, selected, and the status line
/// names both; the originals stay (#46195).
#[test]
fn a_body_and_a_component_cut_together_both_paste_into_another_design() {
    let mut app = crate::SolveApp::new(design_with_cube("Bracket"), crate::Services::default());
    let at = app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Peg"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    app.run("select.set", json!({"items": [Sel::Body { name: "Cube".into() }, Sel::Occurrence { path: vec![at] }]})).unwrap();
    assert!(super::cut(&mut app));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(super::paste(&mut app, None));
    let bodies = |app: &crate::SolveApp| app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(bodies(&app), ["Cube", "Peg"]);
    assert!(app.session.doc.components.iter().any(|c| c.name == "Part"));
    let selected = &app.session.selection;
    assert!(selected.len() == 2 && selected.contains(&Sel::Body { name: "Cube".into() }), "{selected:?}");
    assert!(selected.iter().any(|s| matches!(s, Sel::Occurrence { .. })), "{selected:?}");
    let (said, _, error) = app.status.clone().unwrap();
    assert!(!error && said.contains("Cube as imported bodies") && said.contains("copies of the components"), "{said}");
    crate::documents::switch(&mut app, 0);
    assert_eq!(bodies(&app), ["Cube", "Peg"], "the originals stay");
    assert_eq!(app.session.doc.components.len(), 1);
}

/// Features never leave their design: a cut that holds one leaves another design nothing to paste,
/// while its own design still pastes it.
#[test]
fn a_cut_with_a_feature_leaves_another_design_nothing_to_paste() {
    let mut app = crate::SolveApp::new(design_with_cube("Bracket"), crate::Services::default());
    app.run("solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Pin","operation":"new_body","translate":[10,0,0]})).unwrap();
    let first = app.session.doc.features[0].id;
    app.run("select.set", json!({"items": [Sel::Feature { id: first }, Sel::Body { name: "Pin".into() }]})).unwrap();
    assert!(super::cut(&mut app));
    assert_eq!((app.cut.features.clone(), app.cut.bodies.clone()), (vec![first], vec!["Pin".to_string()]));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(!super::can_paste(&app), "a feature stays in its design");
    crate::documents::switch(&mut app, 0);
    assert!(super::can_paste(&app), "its own design still pastes the cut");
}

/// Components copied in one design paste into another as independent copies with their history
/// (Paste and Paste New alike), named as they were, folded and selected; the original stays.
#[test]
fn components_copied_in_another_design_paste_as_independent_copies() {
    let mut app = plain_app();
    app.session.doc_mut().name = "Bracket".into();
    let at = app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    select(&mut app, json!({"type": "occurrence", "path": [at]}));
    assert!(super::copy(&mut app));
    crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
    assert!(super::can_paste(&app) && super::pasting_components(&app));
    let features = app.session.doc.features.len();
    assert!(super::paste_as(&mut app, None, true));
    let part = app.session.doc.components.iter().find(|c| c.name == "Part").expect("the pasted component").id;
    assert!(app.session.doc.features.len() > features, "with its history");
    let state = app.session.model.state();
    assert_eq!(app.session.doc.model_body_component(state.body("Cube").expect("its body")), part);
    drop(state);
    assert!(matches!(app.session.selection.as_slice(), [Sel::Occurrence { .. }]));
    crate::documents::switch(&mut app, 0);
    assert_eq!(app.session.doc.components.len(), 1, "the original stays as it was");
}

/// Paste New leaves behind a joint to a part that was not copied: the status line says so (the
/// command's reply did, and the window dropped it).
#[test]
fn paste_new_says_which_joint_was_not_copied() {
    let mut app = plain_app();
    let a = app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let b = app.run("component.create", json!({"name":"Base"})).unwrap()["occurrence"].as_u64().unwrap();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[0,0,5],"body_name":"Plate"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    app.run("joint.as_built", json!({"type":"rigid","a":b,"b":a,"name":"Bolted"})).unwrap();
    select(&mut app, json!({"type": "occurrence", "path": [a]}));
    assert!(super::copy(&mut app));
    assert!(super::paste_as(&mut app, None, true));
    assert_eq!(app.session.doc.assembly.joints.len(), 1, "the joint is not copied");
    let status = app.status.as_ref().expect("a status").0.clone();
    assert!(status.starts_with("Pasted a new copy of Part"), "{status}");
    assert!(status.contains("Skipped joint `Bolted`"), "{status}");
}

/// Paste of copied features leaves a body transfer out: that is said too.
#[test]
fn paste_of_features_says_a_body_transfer_was_not_pasted() {
    let mut app = plain_app();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"name":"Base","body_name":"Cube"})).unwrap();
    app.run("component.create", json!({"name":"Part", "activate": false})).unwrap();
    app.run("component.move_bodies", json!({"bodies":["Cube"], "component":"Part"})).unwrap();
    let transfer = app.session.doc.features.last().unwrap().name.clone();
    app.run("timeline.copy", json!({"features": ["Base", transfer]})).unwrap();
    app.run("timeline.paste", json!({"translate": [20, 0, 0]})).unwrap();
    let status = app.status.as_ref().expect("a status").0.clone();
    assert_eq!(status, format!("{transfer} is a body transfer and was not pasted"));
}

/// The status of a copied component names its paste keys the way the platform names them:
/// Cmd on a Mac, Ctrl elsewhere (the shared chord label, not a literal Ctrl).
#[test]
fn copied_component_status_names_paste_keys_as_the_platform_names_them() {
    let mut app = plain_app();
    let at = app.run("component.create", json!({"name": "Part", "activate": false})).unwrap()["occurrence"].as_u64().unwrap();
    select(&mut app, json!({"type": "occurrence", "path": [at]}));
    assert!(super::copy(&mut app));
    let said = app.status.as_ref().expect("copy reports what happened").0.clone();
    let (paste, paste_new) = (crate::ui_kit::chord_label("Ctrl+V"), crate::ui_kit::chord_label("Ctrl+Shift+V"));
    assert_eq!(said, format!("Copied Part:1 ({paste} pastes an instance, {paste_new} a new copy)"));
}

/// Why a copy, cut or paste can't be done is told in the interface language (#22114).
#[test]
fn clipboard_refusals_are_translated() {
    let mut app = plain_app();
    app.preferences.language = "es".into();
    let said = |app: &crate::SolveApp| app.status.as_ref().expect("it says why").0.clone();
    assert!(!super::copy(&mut app));
    assert_eq!(said(&app), "Seleccione geometría de boceto, cuerpos u operaciones de la cronología para copiar");
    assert!(!super::cut(&mut app));
    assert_eq!(said(&app), "Seleccione componentes, cuerpos, bocetos u operaciones de la cronología para cortar");
    assert!(!super::paste(&mut app, None));
    assert_eq!(said(&app), "No hay nada que pegar: copie antes cuerpos u operaciones de la cronología");
}

/// What Copy, Cut and Paste did is told in the interface language too (#22114).
#[test]
fn what_the_clipboard_did_is_translated() {
    let mut app = plain_app();
    app.preferences.language = "de".into();
    let said = |app: &crate::SolveApp| app.status.as_ref().expect("it says what it did").0.clone();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"name":"Base","body_name":"Cube"})).unwrap();
    let part = app.run("component.create", json!({"name":"Part","activate":false})).unwrap();
    let (component, at) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());

    select(&mut app, json!({"type": "body", "name": "Cube"}));
    assert!(super::copy(&mut app));
    assert_eq!(said(&app), "Kopiert: Cube");
    assert!(super::paste(&mut app, None));
    assert_eq!(said(&app), "Eingefügt: Cube (2)");

    select(&mut app, json!({"type": "occurrence", "path": [at]}));
    assert!(super::copy(&mut app));
    let (paste, paste_new) = (crate::ui_kit::chord_label("Ctrl+V"), crate::ui_kit::chord_label("Ctrl+Shift+V"));
    assert_eq!(said(&app), format!("Kopiert: Part:1 ({paste} fügt eine Instanz ein, {paste_new} eine neue Kopie)"));

    let feature = app.session.doc.find_feature("Base").unwrap().id;
    select(&mut app, json!({"type": "feature", "id": feature}));
    assert!(super::copy(&mut app));
    assert_eq!(said(&app), "Kopiert: Base");

    select(&mut app, json!({"type": "body", "name": "Cube (2)"}));
    assert!(super::cut(&mut app));
    assert_eq!(said(&app), "Ausgeschnitten: 1 Körper (Abbrechen mit Esc)");
    assert!(super::paste_into(&mut app, None, false, Some((component, vec![at]))));
    assert_eq!(said(&app), "1 Element verschoben");
}

/// Cut counts what it marked, each kind by its own word, in English as before.
#[test]
fn cut_counts_what_it_marked() {
    let mut app = plain_app();
    let set = |placements: usize, features: usize, bodies: usize| super::CutSet {
        placements: vec![vec![1]; placements],
        features: vec![1; features],
        bodies: vec!["Cube".into(); bodies],
    };
    assert_eq!(super::cut_summary(&app, &set(1, 3, 1)), "Cut 1 component, 3 features, 1 body (Esc to Cancel)");
    assert_eq!(super::cut_summary(&app, &set(2, 1, 0)), "Cut 2 components, 1 feature (Esc to Cancel)");
    app.preferences.language = "de".into();
    assert_eq!(super::cut_summary(&app, &set(1, 3, 2)), "Ausgeschnitten: 1 Komponente, 3 Merkmale, 2 Körper (Abbrechen mit Esc)");
}

/// The same for sketch geometry: copied, pasted and cut.
#[test]
fn what_the_sketch_clipboard_did_is_translated() {
    let (mut h, _) = rectangle();
    h.app.preferences.language = "de".into();
    let said = |h: &Harness| h.app.status.as_ref().expect("it says what it did").0.clone();
    assert!(super::copy(&mut h.app));
    let copied = said(&h);
    assert!(copied.starts_with("Skizzenelemente kopiert: ") && copied.contains(", Abhängigkeiten und Maße: "), "{copied}");
    assert!(super::paste(&mut h.app, None));
    let pasted = said(&h);
    assert!(
        pasted.starts_with("Skizzenelemente eingefügt: ") && pasted.ends_with(" (sie sind ausgewählt: ziehen oder mit M verschieben)"),
        "{pasted}"
    );
    assert!(super::cut(&mut h.app));
    assert!(said(&h).starts_with("Skizzenelemente ausgeschnitten: "), "{}", said(&h));
}

/// Whatever was copied last is what pastes: a component copied after a body replaces it, and a
/// body copied after that replaces the component.
#[test]
fn the_last_copy_is_what_pastes() {
    let mut app = plain_app();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    let at = app.run("component.create", json!({"name":"Part","activate":false})).unwrap()["occurrence"].as_u64().unwrap();
    select(&mut app, json!({"type": "body", "name": "Cube"}));
    assert!(super::copy(&mut app));
    select(&mut app, json!({"type": "occurrence", "path": [at]}));
    assert!(super::copy(&mut app));
    assert!(app.copied_bodies.is_empty() && app.copied_placements == vec![vec![at]]);
    let placements = app.session.doc.occurrences.len();
    assert!(super::paste(&mut app, None));
    assert_eq!(app.session.doc.occurrences.len(), placements + 1, "the component pasted");
    assert!(app.session.model.state().body("Cube (2)").is_none(), "not the body");
    select(&mut app, json!({"type": "body", "name": "Cube"}));
    assert!(super::copy(&mut app));
    assert!(app.copied_placements.is_empty());
    assert!(super::paste(&mut app, None));
    assert!(app.session.model.state().body("Cube (2)").is_some(), "now the body");
    assert_eq!(app.session.doc.occurrences.len(), placements + 1);
}

/// Paste on a group puts what was pasted in that group: a body in a Bodies group, a sketch in a
/// Sketches group.
#[test]
fn pasting_on_a_group_puts_the_copy_in_it() {
    use crate::context_menu::{Target, items, run_item};
    let mut app = plain_app();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let bodies = ObjectId::from_json(&app.run("browser.group", json!({"folder": "bodies", "name": "Kept"})).unwrap()["group"]).unwrap();
    let sketches = ObjectId::from_json(&app.run("browser.group", json!({"folder": "sketches", "name": "Drawn"})).unwrap()["group"]).unwrap();
    let paste_on = |app: &mut crate::SolveApp, group: ObjectId| {
        let item = items(app, &Target::Group { id: group, scope: "c0".into() }).into_iter().find(|i| i.id == "ui.paste").unwrap();
        assert!(item.enabled);
        run_item(app, &item, egui::Pos2::ZERO);
    };
    let holds = |app: &crate::SolveApp, group: ObjectId, key: &str| app.session.doc.browser_groups.iter().any(|g| g.id == group && g.has_item(key));
    select(&mut app, json!({"type": "body", "name": "Cube"}));
    assert!(super::copy(&mut app));
    paste_on(&mut app, bodies);
    assert!(holds(&app, bodies, "Cube (2)"));
    let id = app.session.doc.find_feature("S").unwrap().id;
    select(&mut app, json!({"type": "feature", "id": id}));
    assert!(super::copy(&mut app));
    paste_on(&mut app, sketches);
    let copy = app.session.doc.find_feature("S (2)").unwrap().id;
    assert!(holds(&app, sketches, &copy.to_string()));
}

/// While a component is cut, Paste moves it and Paste New (an independent copy) is off.
#[test]
fn paste_new_is_off_while_a_component_is_cut() {
    use crate::context_menu::{Target, items};
    let mut app = plain_app();
    let at = app.run("component.create", json!({"name":"Part","activate":false})).unwrap()["occurrence"].as_u64().unwrap();
    let holder = app.run("component.create", json!({"name":"Holder","activate":false})).unwrap()["component"].as_u64().unwrap();
    select(&mut app, json!({"type": "occurrence", "path": [at]}));
    assert!(super::cut(&mut app));
    let menu = items(&app, &Target::Component { id: holder });
    let find = |id: &str| menu.iter().find(|i| i.id == id).unwrap();
    assert!(find("ui.paste").enabled);
    assert!(!find("ui.pasteNew").enabled);
}

/// Paste New from a parent component's menu keeps face-attached sketches in a copied child.
#[test]
fn paste_new_into_selected_parent_keeps_child_face_attachment() {
    use crate::context_menu::{Target, items, run_item};

    let mut app = plain_app();
    let parent = app.run("component.create", json!({"name":"Component1"})).unwrap();
    let parent_component = parent["component"].as_u64().unwrap();
    let parent_occurrence = parent["occurrence"].as_u64().unwrap();
    let child = app.run("component.create", json!({"name":"Component2"})).unwrap();
    let child_component = child["component"].as_u64().unwrap();
    let child_occurrence = child["occurrence"].as_u64().unwrap();

    app.run("sketch.create", json!({"plane":"XY","name":"Sketch1"})).unwrap();
    app.run("sketch.circle.center", json!({"center":[0,0],"diameter":32})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch":"Sketch1","distance":10,"operation":"new_body","body_name":"Disc"})).unwrap();
    let source_path = vec![parent_occurrence, child_occurrence];
    let placed = app.session.placed_document();
    let body_name = placed.body_frames_with_source(&app.session.model.state()).into_iter().find(|(_, _, _, path, _)| path == &source_path).unwrap().0;
    let world = app.session.world_state().unwrap();
    let body = world.body(&body_name).unwrap();
    let face = body
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .find(|face| body.body.face_plane(face.index).is_some_and(|plane| plane.normal().dot(cad_values::Vec3::Z) > 0.999))
        .unwrap();
    let uncut_volume = app.run("inspect.measure", json!({"bodies":[body_name]})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    app.run("sketch.create", json!({"plane":{"body":body_name,"face":face.centroid,"index":face.index,"path":source_path},"name":"Sketch2"}))
        .unwrap();
    app.run("sketch.circle.center", json!({"center":[0,0],"diameter":16})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("solid.extrude", json!({"sketch":"Sketch2","distance":-10,"operation":"cut","targets":["Disc"]})).unwrap();
    let cut_volume = app.run("inspect.measure", json!({"bodies":[body_name]})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!(cut_volume < uncut_volume, "the face-attached sketch must cut Disc: {cut_volume} >= {uncut_volume}");

    select(&mut app, json!({"type":"occurrence","path":source_path}));
    assert!(super::copy(&mut app));
    assert!(super::paste_into(&mut app, None, false, Some((parent_component, vec![parent_occurrence]))));
    select(&mut app, json!({"type":"occurrence","path":[parent_occurrence,child_occurrence]}));
    assert!(super::copy(&mut app));
    select(&mut app, json!({"type":"occurrence","path":[parent_occurrence]}));
    assert_eq!(app.session.active_component, child_component);
    let paste_new = items(&app, &Target::Occurrence { path: vec![parent_occurrence] }).into_iter().find(|item| item.id == "ui.pasteNew").unwrap();
    assert!(paste_new.enabled);
    run_item(&mut app, &paste_new, egui::Pos2::ZERO);
    assert!(!app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", app.status);

    let [Sel::Occurrence { path: copied_path }] = app.session.selection.as_slice() else { panic!("Paste New did not select one occurrence") };
    assert_eq!(copied_path.first(), Some(&parent_occurrence));
    let copied_occurrence = *copied_path.last().unwrap();
    let copied_component = app.session.doc.occurrences.iter().find(|occurrence| occurrence.id == copied_occurrence).unwrap().component;
    let copied_body = app
        .session
        .placed_document()
        .body_frames_with_source(&app.session.model.state())
        .into_iter()
        .find(|(_, _, _, body_path, _)| body_path == copied_path)
        .unwrap()
        .0;
    let copied_anchor = app
        .session
        .doc
        .features
        .iter()
        .find_map(|feature| {
            if feature.component != copied_component {
                return None;
            }
            let FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &feature.kind else { return None };
            Some(anchor)
        })
        .expect("copied Sketch2 has no face anchor");
    assert_eq!(copied_anchor.target.body, copied_body);
}

/// A body of a component's second placement is that component's body seen there: it isn't cut on
/// its own (that would take it out of every placement), but it copies, and pastes where that
/// placement shows it.
#[test]
fn a_second_placements_body_copies_but_is_not_cut() {
    let mut app = plain_app();
    let made = app.run("component.create", json!({"name":"B"})).unwrap();
    let b = made["component"].as_u64().unwrap();
    app.run("solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"})).unwrap();
    app.run("component.activate", json!({"component": 0})).unwrap();
    let second = app.run("occurrence.copy", json!({"component": b, "translate": [30, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let placed = app.session.occurrence_placement(&[second]).unwrap();
    let seen = placed.bodies.first().unwrap().world.clone();
    assert_ne!(seen, "Cube", "the second placement shows it under a name of its own");
    select(&mut app, json!({"type": "body", "name": seen}));
    assert!(!super::can_cut(&app));
    assert!(!super::cut(&mut app));
    assert!(app.cut.is_empty() && !super::can_paste(&app));
    assert!(app.status.as_ref().is_some_and(|(text, _, error)| *error && text.contains("placed copy")), "{:?}", app.status);
    select(&mut app, json!({"type": "body", "name": seen}));
    assert!(super::copy(&mut app));
    assert!(super::paste(&mut app, None), "{:?}", app.status);
    let world = app.session.world_state().unwrap();
    let (there, copy) = (world.body(&seen).unwrap().mesh().bounds(), world.body("Cube (2)").expect("the copy").mesh().bounds());
    assert!(there.min.dist(copy.min) < 1e-6 && there.max.dist(copy.max) < 1e-6, "{there:?} vs {copy:?}");
}

/// #26078: a control request between painted frames runs `SolveApp::logic` inside
/// `egui::Context::run_logic`, which leaves the last painted pass's `InputState` in place.
/// One Ctrl+Shift+V (Paste New) of a part inside a linked subassembly must paste once even when
/// followed by many logic-only passes, and a subsequent painted Ctrl+Shift+V must still paste.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn paste_new_from_linked_subassembly_does_not_replay_across_logic_passes() {
    let dir = std::env::temp_dir().join(format!("solidcraft-paste-new-logic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let part_path = dir.join("part.sc");
    let sub_path = dir.join("subassembly.sc");

    // Build and save a linked subassembly containing a child part with a box body.
    let mut part = plain_app();
    part.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    part.run("file.save", json!({"path": part_path.to_string_lossy()})).unwrap();
    let mut sub = plain_app();
    sub.run("component.insert_design", json!({"path": part_path.to_string_lossy(), "name": "SubPart"})).unwrap();
    sub.run("file.save", json!({"path": sub_path.to_string_lossy()})).unwrap();

    for use_paste_event in [false, true] {
        let mut h = Harness::new();
        crate::install_logic_input_guard(&h.ctx);
        let inserted =
            h.app.run("component.insert_design", json!({"path": sub_path.to_string_lossy(), "name": "LinkedSub", "structure": true})).unwrap();
        let sub_occ = inserted["occurrence"].as_u64().unwrap();
        let sub_comp = inserted["component"].as_u64().unwrap();
        let child_occ = h
            .app
            .session
            .doc
            .occurrences
            .iter()
            .find(|occ| occ.parent == sub_comp)
            .expect("linked subassembly must contain its child part occurrence")
            .id;

        // Copy the part inside the linked subassembly via Ctrl+C in a painted pass.
        select(&mut h.app, json!({"type": "occurrence", "path": [sub_occ, child_occ]}));
        h.frames(1);
        let copy_events = if use_paste_event {
            vec![egui::Event::Copy]
        } else {
            vec![egui::Event::Key { key: egui::Key::C, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]
        };
        h.ctx
            .run_ui(egui::RawInput { events: copy_events, ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            })
            .drop_without_applying_deltas();
        for _ in 0..5 {
            let _ = h.ctx.run_logic(&egui::RawInput::default(), |ctx| h.app.logic(ctx));
        }

        // Switch to the top component and trigger Paste New (Ctrl+Shift+V) in one painted pass.
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        let components_before = h.app.session.doc.components.len();
        let occurrences_before = h.app.session.doc.occurrences.len();
        let undo_before = h.app.session.undo.len();

        let paste_new_events = if use_paste_event {
            vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT), egui::Event::Paste("SubPart:1".into())]
        } else {
            vec![
                egui::Event::ModifiersChanged(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT),
                egui::Event::Key {
                    key: egui::Key::V,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                },
            ]
        };
        h.ctx
            .run_ui(egui::RawInput { events: paste_new_events.clone(), ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            })
            .drop_without_applying_deltas();
        assert_eq!(h.app.session.doc.components.len(), components_before + 1, "one painted Paste New makes one copy (paste_event={use_paste_event})");
        assert_eq!(h.app.session.doc.occurrences.len(), occurrences_before + 1);
        let undo_after_first = h.app.session.undo.len();
        assert!(undo_after_first > undo_before);

        // Many logic-only passes (as an AI agent's control requests trigger) must not paste again.
        for _ in 0..25 {
            let _ = h.ctx.run_logic(&egui::RawInput::default(), |ctx| h.app.logic(ctx));
        }
        assert_eq!(
            h.app.session.doc.components.len(),
            components_before + 1,
            "logic-only passes must not replay Ctrl+Shift+V (paste_event={use_paste_event})"
        );
        assert_eq!(h.app.session.doc.occurrences.len(), occurrences_before + 1);
        assert_eq!(h.app.session.undo.len(), undo_after_first);
        assert!(h.ctx.input(|i| i.events.is_empty() && i.raw.events.is_empty() && i.raw.dropped_files.is_empty()));

        // A second genuine painted frame with Ctrl+Shift+V still pastes a second copy.
        h.ctx
            .run_ui(egui::RawInput { events: paste_new_events, ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            })
            .drop_without_applying_deltas();
        assert_eq!(
            h.app.session.doc.components.len(),
            components_before + 2,
            "a later painted Paste New still works (paste_event={use_paste_event})"
        );
        for _ in 0..10 {
            let _ = h.ctx.run_logic(&egui::RawInput::default(), |ctx| h.app.logic(ctx));
        }
        assert_eq!(h.app.session.doc.components.len(), components_before + 2);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// #26078: shortcuts (like Undo) and dropped files read on a painted pass must not replay during
/// logic-only passes, while clipboard text queued for flush still goes out on a logic pass.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn logic_passes_do_not_replay_shortcuts_or_dropped_files_between_painted_frames() {
    let dir = std::env::temp_dir().join(format!("solidcraft-logic-input-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dropped_path = dir.join("dropped.sc");
    let mut seed = plain_app();
    seed.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Seed"})).unwrap();
    seed.run("file.save", json!({"path": dropped_path.to_string_lossy()})).unwrap();

    let mut h = Harness::new();
    crate::install_logic_input_guard(&h.ctx);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box1"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Box2"})).unwrap();
    assert_eq!(h.app.session.doc.features.len(), 2);

    // One painted Ctrl+Z undoes Box2 once; subsequent logic passes must not undo Box1.
    let undo_event = egui::Event::Key { key: egui::Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    h.ctx
        .run_ui(egui::RawInput { events: vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND), undo_event], ..Default::default() }, |ui| {
            h.app.logic(ui.ctx());
            h.app.ui(ui);
        })
        .drop_without_applying_deltas();
    assert_eq!(h.app.session.doc.features.len(), 1);
    for _ in 0..10 {
        let _ = h.ctx.run_logic(&egui::RawInput::default(), |ctx| h.app.logic(ctx));
    }
    assert_eq!(h.app.session.doc.features.len(), 1, "logic-only passes must not replay Ctrl+Z");

    // Queued clipboard text still flushes during a logic-only pass.
    super::leave_text(&mut h.app, "from-logic-pass".into());
    let logic_out = h.ctx.run_logic(&egui::RawInput::default(), |ctx| h.app.logic(ctx));
    assert!(
        logic_out.platform_output.commands.contains(&egui::OutputCommand::CopyText("from-logic-pass".into())),
        "a logic pass must still flush pending clipboard text"
    );

    // A dropped file is consumed once on its painted pass and not replayed on logic passes.
    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    let dropped = std::sync::Arc::new(Dropped(dropped_path.clone()));
    let docs_before_drop = h.app.docs.count();
    h.ctx
        .run_ui(egui::RawInput { dropped_files: vec![dropped], ..Default::default() }, |ui| {
            h.app.logic(ui.ctx());
        })
        .drop_without_applying_deltas();
    assert!(h.ctx.input(|i| i.raw.dropped_files.is_empty()), "dropped_files must be cleared once logic reads them");
    // The drop starts a load on the file-load thread; let it land (by logic passes, no sleeps on a
    // fixed budget) so the count below does not race the worker. The drop opened exactly one tab.
    let began = std::time::Instant::now();
    while !h.app.file_load.idle() {
        assert!(began.elapsed() < std::time::Duration::from_secs(120), "the dropped file's load went on");
        let _ = h.ctx.run_logic(&egui::RawInput::default(), |ctx| h.app.logic(ctx));
        std::thread::yield_now();
    }
    let docs_after_drop = h.app.docs.count();
    assert_eq!(docs_after_drop, docs_before_drop + 1, "the drop opens the file exactly once");
    for _ in 0..10 {
        let _ = h.ctx.run_logic(&egui::RawInput::default(), |ctx| h.app.logic(ctx));
    }
    assert!(h.app.file_load.idle(), "logic-only passes must not queue the dropped file again");
    assert_eq!(h.app.docs.count(), docs_after_drop, "logic-only passes must not reopen dropped files");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clipboard_shortcut_between_two_escapes_does_not_finish_sketch() {
    let (mut h, _) = rectangle();
    // Only with the double-Esc preference on (off by default) could two Escapes finish it.
    h.app.preferences.escape_twice_finishes_sketch = true;
    crate::install_logic_input_guard(&h.ctx);
    assert!(super::copy(&mut h.app));
    h.app.run("select.clear", json!({})).unwrap();
    assert!(h.app.session.active_sketch.is_some());

    let press = |h: &mut Harness, time: f64, events: Vec<egui::Event>| {
        h.ctx
            .run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            })
            .drop_without_applying_deltas();
    };
    let esc = vec![
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
        egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE },
    ];
    let paste = vec![
        egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
        egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND },
        egui::Event::Key { key: egui::Key::V, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::COMMAND },
    ];

    // Escape, then Ctrl+V, then Escape across separate frames within 0.4s must not finish sketch.
    press(&mut h, 10.0, esc.clone());
    assert!(h.app.last_escape.is_some());
    press(&mut h, 10.1, paste.clone());
    assert!(h.app.last_escape.is_none(), "handled Ctrl+V must reset last_escape");
    h.app.run("select.clear", json!({})).unwrap();
    press(&mut h, 10.2, esc.clone());
    assert!(h.app.session.active_sketch.is_some(), "Ctrl+V between two Escapes must not finish the sketch");

    // Batched in one pass: Escape followed by Ctrl+V must reset last_escape AFTER Escape so a
    // following Escape within 0.4s does not finish the sketch.
    let mut esc_then_paste = esc.clone();
    esc_then_paste.extend(paste.clone());
    press(&mut h, 12.0, esc_then_paste);
    assert!(h.app.last_escape.is_none(), "Ctrl+V after Escape in the same pass must reset last_escape");
    h.app.run("select.clear", json!({})).unwrap();
    press(&mut h, 12.1, esc.clone());
    assert!(h.app.session.active_sketch.is_some(), "Escape after batched [Escape, Ctrl+V] must not finish the sketch");

    // Batched in one pass: Escape, Ctrl+V, Escape all in one pass must not finish the sketch.
    let mut esc_paste_esc = esc.clone();
    esc_paste_esc.extend(paste.clone());
    esc_paste_esc.extend(esc.clone());
    press(&mut h, 14.0, esc_paste_esc);
    assert!(h.app.session.active_sketch.is_some(), "[Escape, Ctrl+V, Escape] in one pass must not finish the sketch");

    // Batched in one pass: Ctrl+V BEFORE Escape keeps Escape's timestamp so a following Escape
    // within 0.4s still finishes the sketch.
    let mut paste_then_esc = paste;
    paste_then_esc.extend(esc.clone());
    h.app.run("select.clear", json!({})).unwrap();
    press(&mut h, 16.0, paste_then_esc);
    assert!(h.app.last_escape.is_some(), "Escape after Ctrl+V in the same pass must keep last_escape");
    h.app.run("select.clear", json!({})).unwrap();
    press(&mut h, 16.1, esc);
    assert!(h.app.session.active_sketch.is_none(), "two consecutive Escapes after Ctrl+V must finish the sketch");
}

/// #37194: Copy with a face selected copies nothing, and its message names the tool that copies a
/// face, which the Edit menu reaches too. With nothing selected it still asks for something to
/// copy, and the menu's Copy stays grey.
#[test]
fn copying_a_face_points_to_offset_surface() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    for (items, offered, message) in [
        (json!([{"type": "face", "body": "Block", "point": [20, 15, 20]}]), true, tr!("clipboard.copy_face").to_string()),
        (json!([]), false, tr!("clipboard.select_to_copy").to_string()),
    ] {
        h.app.run("select.set", json!({ "items": items })).unwrap();
        assert_eq!(super::edit_menu(&h.app, &h.ctx).copy, offered, "{items}: the Edit menu");
        assert!(!super::copy(&mut h.app), "{items}: nothing is copied");
        assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains(&message)), "{items}: {:?}", h.app.status);
    }
}
