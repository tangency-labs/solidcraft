//! Docked and floating command dialogs keep their size, their actions and their dragged place
//! (`frame::drag_dock`, `frame::offset_anchor`) in the running app.

#[test]
fn feature_forms_use_available_height_and_keep_actions_visible() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        use crate::scenario::Harness;
        use serde_json::json;
        for (width, height, scale) in [(1400.0, 900.0, 1.0), (1400.0, 950.0, 2.0)] {
            let mut h = Harness::new();
            h.call("ui.set", json!({"layout":mode}));
            h.app.preferences.ui_scale = scale;
            h.call("ui.resize", json!({"width":width / scale,"height":height / scale}));
            h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.step(&json!({"start":"solid.extrude"})).unwrap();
            h.frames(10);
            let dialog = h.app.viewport.dialog_rect.unwrap();
            let dialog_content = crate::scenario::count_of("dialog:body:content_height").unwrap();
            let viewport = h.app.viewport.rect.unwrap();
            assert!(dialog.height() > 230.0, "scale={scale}: {dialog:?}");
            assert!(viewport.expand(1.0).contains_rect(dialog), "scale={scale}: {dialog:?} outside {viewport:?}");
            assert!(h.widget("Distance").is_some(), "distance must be visible without scrolling");
            if scale == 1.0 {
                assert!(h.widget("Operation").is_some(), "operation must be visible without scrolling");
            }
            assert!(dialog.contains(crate::scenario::handle_at("dialog:OK").unwrap()));
            assert!(h.widget("Cancel").is_some(), "cancel must be visible without scrolling");
            h.step(&json!({"widget":"Cancel"})).unwrap();
            assert!(h.app.dialog.is_none());
            h.step(&json!({"start":"solid.shell"})).unwrap();
            h.frames(8);
            let short = h.app.viewport.dialog_rect.unwrap();
            let short_content = crate::scenario::count_of("dialog:body:content_height").unwrap();
            assert!(short_content < dialog_content, "short forms have less content even when both need scrolling: {short_content}, {dialog_content}");
            assert!(short.height() <= dialog.height(), "short forms cannot grow taller: {short:?}, {dialog:?}");
            let t = solidcraft_theme::Tokens::get();
            let chrome = f64::from(t.form_header_height + t.form_footer_height + t.form_gap_y * 2.0 + t.space_2);
            if short_content + chrome < f64::from(dialog.height()) {
                assert!(short.height() < dialog.height(), "unconstrained short forms must shrink: {short:?}, {dialog:?}");
            }
            assert!(viewport.expand(1.0).contains_rect(short));
            assert!(h.widget("Cancel").is_some());
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.step(&json!({"start":"solid.hole"})).unwrap();
            if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Hole { kind, opts, .. }, .. }) = h.app.dialog.as_mut() {
                *kind = 1;
                opts.tapped = true;
            }
            h.frames(8);
            let long = h.app.viewport.dialog_rect.unwrap();
            assert!(viewport.expand(1.0).contains_rect(long), "long form clipped: {long:?}");
            assert!(h.widget("Cancel").is_some(), "long-form actions must stay visible");
            assert!(long.contains(crate::scenario::handle_at("dialog:OK").unwrap()));
            h.step(&json!({"widget":"Cancel"})).unwrap();
            assert!(h.app.dialog.is_none());
        }
    }
}

/// #5086: while a docked dialog's title is dragged, the pointer can outrun the dialog; the
/// model under it must not highlight until the drag ends.
#[test]
fn dragging_a_docked_dialog_blocks_viewport_hover() {
    use crate::scenario::Harness;
    use serde_json::json;

    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.call("ui.resize", json!({"width": 2400, "height": 900}));
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.call("ui.view", json!({"view": "fit"}));
        h.app.ui.pick_mode = solidcraft_engine::PickMode::Bodies;
        let viewport = h.app.viewport.rect.unwrap();
        let p = crate::viewport::projection(&h.app, viewport).to_screen(cad_values::Vec3::new(20.0, 15.0, 10.0)).unwrap();
        h.call("ui.move", json!({"x": p.x, "y": p.y}));
        assert!(h.app.viewport.hover.is_some(), "the uncovered model must highlight");
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.frames(6);
        let title = crate::scenario::handle_at("dialog:title").unwrap();
        assert!(!h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_params_dialog"))).unwrap().contains(p));
        h.call("ui.move", json!({"x": title.x, "y": title.y}));
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: title,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        });
        h.frame();
        h.app.synthetic.push(egui::Event::PointerMoved(p));
        h.frame();
        assert!(h.ctx.dragged_id().is_some(), "the title must own the drag");
        assert!(!h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_params_dialog"))).unwrap().contains(p), "the pointer must outrun the dialog");
        assert!(h.app.viewport.hover.is_none(), "dragging a dialog must block model highlights");
        assert!(h.app.viewport.mouse.is_none(), "the viewport must not receive the drag pointer");
        h.frames(2);
        assert!(h.app.viewport.hover.is_none(), "a stationary drag must still block highlights");
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
        h.frame();
        h.app.params = None;
        h.frames(2);
        assert!(h.app.viewport.hover.is_some(), "hover must return after the dialog closes");
    }
}

/// #1335: a dialog keeps its size while its Select chip is hovered, and its title band
/// drags it; reopened, it is docked again.
#[test]
fn a_docked_dialog_keeps_its_size_under_the_pointer_and_moves_by_its_title() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        use crate::scenario::Harness;
        use serde_json::json;
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.call("ui.resize", json!({"width":1400.0,"height":900.0}));
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.frames(6);
        let rest = h.app.viewport.dialog_rect.unwrap();
        let chip = crate::scenario::handle_at("dialog:Plane").unwrap();
        h.call("ui.move", json!({"x": chip.x, "y": chip.y}));
        h.frames(6);
        let hovered = h.app.viewport.dialog_rect.unwrap();
        assert!((hovered.size() - rest.size()).length() < 0.01, "hovering resized the dialog: {rest:?} -> {hovered:?}");
        // Drag the published title band, independent of similarly labelled toolbar controls.
        let title = crate::scenario::handle_at("dialog:title").unwrap();
        h.call("ui.drag", json!({"x0": title.x, "y0": title.y, "x1": title.x - 300.0, "y1": title.y + 120.0, "steps": 8}));
        h.frames(4);
        let moved = h.app.viewport.dialog_rect.unwrap();
        assert!((moved.min - rest.min - egui::vec2(-300.0, 120.0)).length() < 2.0, "{rest:?} -> {moved:?}");
        assert!(h.app.dialog.is_some(), "dragging the title keeps the dialog open");
        // Dragged far off, it stays on screen.
        let title = crate::scenario::handle_at("dialog:title").unwrap();
        h.call("ui.drag", json!({"x0": title.x, "y0": title.y, "x1": title.x + 3000.0, "y1": title.y + 3000.0, "steps": 8}));
        h.frames(4);
        let viewport = h.app.viewport.rect.unwrap();
        assert!(viewport.contains(h.app.viewport.dialog_rect.unwrap().min));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none());
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.frames(6);
        // Test change: a dragged dialog keeps its place only until it closes (#22388).
        assert!((h.app.viewport.dialog_rect.unwrap().min - rest.min).length() < 0.01, "reopening opens docked");
    }
}

/// A dragged dialog stays while open and the next opens docked.
#[test]
fn a_dragged_dialog_stays_while_open_and_the_next_opens_docked() {
    use crate::scenario::Harness;
    use serde_json::json;
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.call("ui.resize", json!({"width":1400.0,"height":900.0}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance":10})).unwrap();
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(6);
        let rest = h.app.viewport.dialog_rect.unwrap();
        let title = crate::scenario::handle_at("dialog:title").unwrap();
        h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x-300.0,"y1":title.y+60.0,"steps":8}));
        h.frames(10);
        let moved = h.app.viewport.dialog_rect.unwrap();
        assert!((moved.min - rest.min - egui::vec2(-300.0, 60.0)).length() < 2.0, "stays while open: {rest:?} -> {moved:?}");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(4);
        assert!(h.app.dialog.is_none());
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(6);
        let again = h.app.viewport.dialog_rect.unwrap();
        assert!((again.min - rest.min).length() < 2.0, "the next opens docked: {rest:?} -> {again:?}");
    }
}

/// One frame in which `key` is pressed, with no frame of its own before or after it.
fn press(h: &mut crate::scenario::Harness, key: egui::Key, modifiers: egui::Modifiers) {
    h.frame_with(vec![egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }]);
}

/// #22388: a dragged dialog keeps its place only while it is open. A dialog closed and replaced on
/// the very next frame opens docked: OK, then Repeat Last Command at once; Esc, then Repeat at once;
/// and Cancel with another command started before the next frame.
#[test]
fn a_dragged_dialog_is_forgotten_when_the_next_opens_on_the_next_frame() {
    use crate::scenario::Harness;
    use serde_json::json;
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        for close in ["ok", "escape", "start"] {
            let mut h = Harness::new();
            h.call("ui.set", json!({"layout":mode}));
            h.call("ui.resize", json!({"width":1400.0,"height":900.0}));
            h.step(&json!({"start":"solid.box"})).unwrap();
            h.frames(6);
            let rest = h.app.viewport.dialog_rect.unwrap();
            let title = crate::scenario::handle_at("dialog:title").unwrap();
            h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x-300.0,"y1":title.y+60.0,"steps":8}));
            h.frames(10);
            let moved = h.app.viewport.dialog_rect.unwrap();
            assert!((moved.min - rest.min - egui::vec2(-300.0, 60.0)).length() < 2.0, "{mode:?} {close}: stays while open: {rest:?} -> {moved:?}");
            match close {
                "ok" => {
                    press(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
                    for _ in 0..120 {
                        if h.app.dialog.is_none() {
                            break;
                        }
                        h.frame();
                    }
                    assert!(h.app.dialog.is_none(), "{mode:?}: OK closes the dialog");
                    press(&mut h, egui::Key::R, egui::Modifiers::SHIFT);
                }
                "escape" => {
                    press(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
                    assert!(h.app.dialog.is_none(), "{mode:?}: Esc closes the dialog");
                    press(&mut h, egui::Key::R, egui::Modifiers::SHIFT);
                }
                _ => {
                    crate::dialogs::cancel(&mut h.app);
                    h.app.start("solid.box");
                }
            }
            h.frames(6);
            assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.box"), "{mode:?} {close}: the next dialog is open");
            let again = h.app.viewport.dialog_rect.unwrap();
            assert!((again.min - rest.min).length() < 2.0, "{mode:?} {close}: the next opens docked: {rest:?} -> {again:?}");
        }
    }
}

fn tall_hole_dialog(mode: Option<crate::ui_kit::LayoutMode>) -> crate::scenario::Harness {
    use serde_json::json;
    let mut h = crate::scenario::Harness::new();
    if let Some(mode) = mode {
        h.call("ui.set", json!({"layout": mode}));
    }
    h.call("ui.resize", json!({"width": 1400.0, "height": 700.0}));
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":10})).unwrap();
    h.call("ui.view", json!({"view": "fit"}));
    h.step(&json!({"start":"solid.hole"})).unwrap();
    let viewport = h.app.viewport.rect.unwrap();
    let at = crate::viewport::projection(&h.app, viewport).to_screen([20.0, 20.0, 10.0].into()).unwrap();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Hole { kind, opts, .. }, .. }) = h.app.dialog.as_mut() {
        *kind = 1;
        opts.tapped = true;
    }
    h.frames(10);
    h
}

#[test]
fn a_tall_operation_dialog_ends_above_history_and_scrolls() {
    use serde_json::json;
    let mut h = tall_hole_dialog(None);
    let history = h.app.shell.history.expect("History is shown");
    let dialog = h.app.viewport.dialog_rect.unwrap();
    assert!(dialog.bottom() <= history.top(), "the dialog {dialog:?} ends above History {history:?}");
    let ok = crate::scenario::rect_of("dialog:ok").expect("OK");
    assert!(dialog.contains_rect(ok), "OK {ok:?} is inside the dialog {dialog:?}");
    assert!(ok.bottom() <= history.top(), "OK {ok:?} is above History {history:?}");
    let body = crate::scenario::rect_of("dialog:body:viewport").expect("the body");
    let content = crate::scenario::count_of("dialog:body:content_height").unwrap();
    assert!(f64::from(body.height()) < content, "the body {body:?} scrolls its {content} px of rows");
    let features = h.app.session.doc.features.len();
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.frames(2);
    for _ in 0..500 {
        if h.app.applying.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.frames(2);
    assert!(h.app.dialog.is_none(), "OK closes the dialog");
    assert_eq!(h.app.session.doc.features.len(), features + 1, "OK adds the hole");
}

#[test]
fn a_dialog_dragged_to_just_above_history_keeps_its_ok() {
    use serde_json::json;
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = tall_hole_dialog(Some(mode));
        let history = h.app.shell.history.expect("History is shown");
        let title = crate::scenario::handle_at("dialog:title").unwrap();
        let top = h.app.viewport.dialog_rect.unwrap().top();
        let to = history.top() - 30.0 + (title.y - top);
        h.call("ui.drag", json!({"x0": title.x, "y0": title.y, "x1": title.x, "y1": to, "steps": 10}));
        h.frames(6);
        let dialog = h.app.viewport.dialog_rect.unwrap();
        assert!(dialog.top() < history.top(), "{mode:?}: the dialog's top {dialog:?} is above History {history:?}");
        assert!(history.top() - dialog.top() < 150.0, "{mode:?}: the top {dialog:?} is inside the chrome band above History {history:?}");
        let ok = crate::scenario::rect_of("dialog:ok").expect("OK");
        assert!(dialog.contains_rect(ok), "{mode:?}: OK {ok:?} is inside the dialog {dialog:?}");
    }
}

#[test]
fn a_history_beside_the_dialog_does_not_shorten_it() {
    use serde_json::json;
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width": 1400.0, "height": 700.0}));
    h.app
        .run_panel_command(
            "panel.move",
            &json!({
                "target": {"type": "instance", "id": "history"},
                "destination": {"type": "new_section", "section": "test-left-history", "index": 0,
                    "location": {"type": "floating", "origin": {"x": 20, "y": 400}}, "size": {"width": 400, "height": 240}}
            }),
        )
        .unwrap();
    h.frames(4);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":10})).unwrap();
    h.step(&json!({"start":"solid.hole"})).unwrap();
    if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Hole { kind, opts, .. }, .. }) = h.app.dialog.as_mut() {
        *kind = 1;
        opts.tapped = true;
    }
    h.frames(10);
    let history = h.app.shell.history.expect("History is shown");
    let dialog = h.app.viewport.dialog_rect.unwrap();
    assert!(history.right() < dialog.left(), "History {history:?} is beside the dialog {dialog:?}");
    assert!(dialog.bottom() > history.top(), "the dialog {dialog:?} is not cut at History's top {history:?}");
    let ok = crate::scenario::rect_of("dialog:ok").expect("OK");
    assert!(dialog.contains_rect(ok), "OK {ok:?} is inside the dialog {dialog:?}");
}

/// A tool's dialog dropped by its title beside the navigation bar at the bottom of the view docks
/// there, left or right of the bar, and that tool's dialog opens there again; another tool's
/// still opens at the view's edge. Dragged away from the bar it floats where it was dropped, and
/// the next opens at the edge again.
#[test]
fn a_dialog_dropped_beside_the_navigation_bar_docks_there_for_its_tool() {
    use crate::scenario::Harness;
    use serde_json::json;
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.call("ui.resize", json!({"width":1600.0,"height":900.0}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance":10})).unwrap();
        let open = |h: &mut Harness, tool: &str| {
            h.step(&json!({"start":tool})).unwrap();
            h.frames(8);
            h.app.viewport.dialog_rect.unwrap()
        };
        let close = |h: &mut Harness| {
            h.step(&json!({"key":"Escape"})).unwrap();
            h.frames(3);
            assert!(h.app.dialog.is_none());
        };
        // Drag the dialog by its title so its top-left corner lands at `to`.
        let drop_at = |h: &mut Harness, to: egui::Pos2| {
            let from = h.app.viewport.dialog_rect.unwrap();
            let title = crate::scenario::handle_at("dialog:title").unwrap();
            let end = title + (to - from.min);
            h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":end.x,"y1":end.y,"steps":8}));
            h.frames(10);
            h.app.viewport.dialog_rect.unwrap()
        };
        let rest = open(&mut h, "solid.extrude");
        let bar = crate::scenario::rect_of("nav:outer").expect("the navigation bar");
        assert!(bar.center().y > rest.center().y, "{mode:?}: the bar is at the bottom of the view: {bar:?}");
        let beside_left = |r: egui::Rect, bar: egui::Rect| (r.right() - (bar.left() - 8.0)).abs() < 2.0 && (r.bottom() - bar.bottom()).abs() < 2.0;
        let beside_right = |r: egui::Rect, bar: egui::Rect| (r.left() - (bar.right() + 8.0)).abs() < 2.0 && (r.bottom() - bar.bottom()).abs() < 2.0;

        // Dropped a little left of the bar and above it: it snaps beside it, level with its bottom.
        let docked = drop_at(&mut h, egui::pos2(bar.left() - rest.width() - 20.0, bar.bottom() - rest.height() - 15.0));
        assert!(beside_left(docked, bar), "{mode:?}: docked left of the bar {bar:?}: {docked:?}");
        close(&mut h);
        let again = open(&mut h, "solid.extrude");
        assert!(beside_left(again, bar), "{mode:?}: Extrude opens docked again: {again:?}");
        close(&mut h);
        let shell = open(&mut h, "solid.shell");
        assert!(
            (shell.right() - rest.right()).abs() < 2.0 && !shell.intersects(bar.expand(8.5)),
            "{mode:?}: another tool opens at the edge: {shell:?}"
        );
        close(&mut h);

        // Moved to the bar's right side.
        open(&mut h, "solid.extrude");
        let right = drop_at(&mut h, egui::pos2(bar.right() + 25.0, bar.bottom() - rest.height() - 10.0));
        assert!(beside_right(right, bar), "{mode:?}: docked right of the bar {bar:?}: {right:?}");
        close(&mut h);
        let again = open(&mut h, "solid.extrude");
        assert!(beside_right(again, bar), "{mode:?}: Extrude opens docked right: {again:?}");

        // Dragged away it floats where it was dropped, and the next opens at the edge.
        let away = again.min - egui::vec2(300.0, 40.0);
        let floating = drop_at(&mut h, away);
        assert!((floating.min - away).length() < 3.0, "{mode:?}: floats where dropped: {floating:?}");
        close(&mut h);
        let next = open(&mut h, "solid.extrude");
        assert!((next.min - rest.min).length() < 2.0, "{mode:?}: opens at the edge again: {rest:?} -> {next:?}");
    }
}

/// Drag the open dialog by its title so its top-left corner lands at `to`.
fn drop_dialog_at(h: &mut crate::scenario::Harness, to: egui::Pos2) -> egui::Rect {
    let from = h.app.viewport.dialog_rect.unwrap();
    let title = crate::scenario::handle_at("dialog:title").unwrap();
    let end = title + (to - from.min);
    h.call("ui.drag", serde_json::json!({"x0":title.x,"y0":title.y,"x1":end.x,"y1":end.y,"steps":8}));
    h.frames(10);
    h.app.viewport.dialog_rect.unwrap()
}

/// A dialog docked beside the navigation bar that grows or shrinks (Hole's form changes with its
/// type) keeps its bottom level with the bar's: on the frame it grows, by the next when it shrinks.
#[test]
fn a_docked_dialog_stays_level_with_the_bar_as_it_grows_and_shrinks() {
    use crate::scenario::Harness;
    use serde_json::json;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600.0,"height":1000.0}));
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"start":"solid.hole"})).unwrap();
    h.frames(8);
    let rest = h.app.viewport.dialog_rect.unwrap();
    let bar = crate::scenario::rect_of("nav:outer").expect("the navigation bar");
    let docked = drop_dialog_at(&mut h, egui::pos2(bar.left() - rest.width() - 20.0, bar.bottom() - rest.height() - 10.0));
    let level = |r: egui::Rect| (r.bottom() - bar.bottom()).abs() < 1.0 && (r.right() - (bar.left() - 8.0)).abs() < 1.0;
    assert!(level(docked), "docked left of the bar {bar:?}: {docked:?}");
    let mut heights = Vec::new();
    for tapped in [true, false] {
        if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Hole { kind, opts, .. }, .. }) = h.app.dialog.as_mut() {
            *kind = usize::from(tapped);
            opts.tapped = tapped;
        }
        // Growing, it is level on the frame it changes; shrinking, by the next frame at the
        // latest, with no input to wake it.
        h.frames(if tapped { 1 } else { 2 });
        let now = h.app.viewport.dialog_rect.unwrap();
        assert!(level(now), "tapped={tapped}: level with the bar {bar:?} after it resized: {now:?} (was {docked:?})");
        heights.push(now.height());
    }
    assert!(heights[0] > docked.height() + 20.0 && heights[1] < heights[0] - 20.0, "the form grew, then shrank: {docked:?}, {heights:?}");
    // A form too tall for the room scrolls; folded, it stays level with the bar, and so does it
    // unfolded again.
    if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Hole { kind, opts, .. }, .. }) = h.app.dialog.as_mut() {
        *kind = 1;
        opts.tapped = true;
    }
    h.frames(2);
    assert!(crate::ui_kit::Panel::wanted_height(&h.ctx, egui::Id::unique(("sc_dialog", "HOLE"))) > 0.0, "the tapped form scrolls here");
    for fold in [true, false] {
        h.app.dialog.as_mut().unwrap().collapsed = fold;
        h.frames(2);
        let now = h.app.viewport.dialog_rect.unwrap();
        assert!(level(now), "folded={fold}: level with the bar {bar:?}: {now:?}");
    }
}

/// Redefine Sketch's dialog docks beside the navigation bar like a tool's, and opens there again.
#[test]
fn redefine_sketch_docks_beside_the_navigation_bar() {
    use crate::scenario::Harness;
    use serde_json::json;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600.0,"height":1000.0}));
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    h.settle();
    let open = |h: &mut Harness| {
        crate::browser::redefine_sketch(&mut h.app, sketch);
        h.frames(8);
        h.app.viewport.dialog_rect.unwrap()
    };
    let rest = open(&mut h);
    let bar = crate::scenario::rect_of("nav:outer").expect("the navigation bar");
    let docked = drop_dialog_at(&mut h, egui::pos2(bar.right() + 20.0, bar.bottom() - rest.height() - 10.0));
    let level = |r: egui::Rect| (r.bottom() - bar.bottom()).abs() < 1.0 && (r.left() - (bar.right() + 8.0)).abs() < 1.0;
    assert!(level(docked), "docked right of the bar {bar:?}: {docked:?}");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.tree.redefine.is_none());
    let again = open(&mut h);
    assert!(level(again), "opens docked again: {again:?}");
}

/// Drag the open dialog's title to `to` (top-left corner of the card) and leave the pointer held down.
fn hold_dialog_at(h: &mut crate::scenario::Harness, to: egui::Pos2) -> egui::Pos2 {
    let from = h.app.viewport.dialog_rect.unwrap();
    let title = crate::scenario::handle_at("dialog:title").unwrap();
    let end = title + (to - from.min);
    h.call("ui.move", serde_json::json!({"x": title.x, "y": title.y}));
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: title,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    h.frame();
    for step in 1..=8 {
        let t = step as f32 / 8.0;
        let p = title.lerp(end, t);
        h.app.synthetic.push(egui::Event::PointerMoved(p));
        h.frame();
    }
    end
}

fn release_pointer(h: &mut crate::scenario::Harness, pos: egui::Pos2) {
    h.app.synthetic.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.frames(8);
}

fn left_browser_rect(app: &crate::SolveApp) -> egui::Rect {
    crate::shell::left_panels(app).into_iter().reduce(|a, b| a.union(b)).expect("a left-side Browser panel")
}

/// Dragging any command dialog near the right edge of the Browser shows a live snap preview,
/// docks it there on release, remembers that side across commands and restarts, and dragging it
/// back to the right edge restores the default right side.
#[test]
fn dragging_command_dialog_beside_browser_snaps_and_remembers_for_all_dialogs() {
    use crate::scenario::Harness;
    use serde_json::json;
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 10})).unwrap();
        h.frames(6);

        let browser = left_browser_rect(&h.app);
        h.step(&json!({"start": "solid.extrude"})).unwrap();
        h.frames(8);
        let rest_right = h.app.viewport.dialog_rect.unwrap();
        assert_eq!(h.app.preferences.dialog_side, "");
        assert!(rest_right.center().x > h.app.viewport.rect.unwrap().center().x, "{mode:?}: default opens right: {rest_right:?}");

        // Hold Extrude within the cross-side snap zone just right of the Browser.
        let end = hold_dialog_at(&mut h, egui::pos2(browser.right() + 24.0, rest_right.top() + 40.0));
        let preview = crate::scenario::rect_of("dialog:snap_preview").expect("snap preview beside Browser");
        assert!(preview.left() >= browser.right() - 0.5, "{mode:?}: preview clears Browser {browser:?}: {preview:?}");
        assert!(preview.left() <= browser.right() + 24.0, "{mode:?}: preview hugs Browser {browser:?}: {preview:?}");

        release_pointer(&mut h, end);
        let docked_left = h.app.viewport.dialog_rect.unwrap();
        assert_eq!(h.app.preferences.dialog_side, "left", "{mode:?}: remembered left side");
        assert!(docked_left.left() >= browser.right() - 0.5, "{mode:?}: docked left clears Browser {browser:?}: {docked_left:?}");
        assert!(docked_left.left() <= browser.right() + 24.0, "{mode:?}: docked left hugs Browser {browser:?}: {docked_left:?}");

        // Another command opens beside the Browser automatically.
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(3);
        h.step(&json!({"start": "solid.shell"})).unwrap();
        h.frames(8);
        let shell_left = h.app.viewport.dialog_rect.unwrap();
        assert!(
            shell_left.left() >= browser.right() - 0.5 && shell_left.left() <= browser.right() + 24.0,
            "{mode:?}: shell opens beside Browser: {shell_left:?}"
        );

        // Saved preferences restore the left-docked side in a fresh session.
        let saved = h.app.prefs();
        let mut h2 = Harness::new();
        h2.app.load_prefs(&saved);
        h2.call("ui.set", json!({"layout": mode}));
        h2.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
        h2.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h2.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
        h2.app.run("sketch.finish", json!({})).unwrap();
        h2.frames(6);
        let browser2 = left_browser_rect(&h2.app);
        h2.step(&json!({"start": "solid.extrude"})).unwrap();
        h2.frames(8);
        let reopened_left = h2.app.viewport.dialog_rect.unwrap();
        assert_eq!(h2.app.preferences.dialog_side, "left");
        assert!(
            reopened_left.left() >= browser2.right() - 0.5 && reopened_left.left() <= browser2.right() + 24.0,
            "{mode:?}: fresh session keeps left dock: {reopened_left:?}"
        );

        // Dragging back near the right viewport edge previews and restores Right for all dialogs.
        let vp = h2.app.viewport.rect.unwrap();
        let end = hold_dialog_at(&mut h2, egui::pos2(vp.right() - reopened_left.width() - 20.0, reopened_left.top() + 30.0));
        let preview = crate::scenario::rect_of("dialog:snap_preview").expect("snap preview on right edge");
        assert!((preview.right() - vp.right()).abs() <= 24.0, "{mode:?}: right preview hugs edge {vp:?}: {preview:?}");
        release_pointer(&mut h2, end);
        assert_eq!(h2.app.preferences.dialog_side, "", "{mode:?}: restored default right side");
        h2.step(&json!({"key": "Escape"})).unwrap();
        h2.frames(3);
        h2.step(&json!({"start": "solid.shell"})).unwrap();
        h2.frames(8);
        let shell_right = h2.app.viewport.dialog_rect.unwrap();
        assert!(shell_right.center().x > vp.center().x, "{mode:?}: next command opens right again: {shell_right:?}");
    }
}

/// Dropping a dialog outside the snap zones floats only that dialog without changing `dialog_side`;
/// dragging straight down along the same edge also floats smoothly instead of snapping back.
#[test]
fn dropping_command_dialog_away_from_browser_floats_only_that_dialog() {
    use crate::scenario::Harness;
    use serde_json::json;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 10})).unwrap();
    h.frames(6);

    let browser = left_browser_rect(&h.app);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(8);
    let rest_right = h.app.viewport.dialog_rect.unwrap();

    // Drag to left half clearly away from Browser: no snap preview, floats, global side unchanged.
    let unsnapped = egui::pos2(browser.right() + 140.0, rest_right.top() + 80.0);
    let end = hold_dialog_at(&mut h, unsnapped);
    assert!(crate::scenario::rect_of("dialog:snap_preview").is_none(), "no snap preview outside snap zone");
    release_pointer(&mut h, end);
    let floated = h.app.viewport.dialog_rect.unwrap();
    assert!((floated.min - unsnapped).length() < 4.0, "floats where dropped: {unsnapped:?} -> {floated:?}");
    assert_eq!(h.app.preferences.dialog_side, "");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(8);
    assert!((h.app.viewport.dialog_rect.unwrap().min - rest_right.min).length() < 2.0, "reopening opens right");

    // Dock left explicitly by dropping beside Browser.
    let left_docked = drop_dialog_at(&mut h, egui::pos2(browser.right() + 10.0, rest_right.top()));
    assert_eq!(h.app.preferences.dialog_side, "left");

    // Drag straight down 180px along the Browser edge: must float there, not snap back to the top.
    let lower = egui::pos2(left_docked.left(), left_docked.top() + 180.0);
    let end = hold_dialog_at(&mut h, lower);
    assert!(crate::scenario::rect_of("dialog:snap_preview").is_none(), "vertical drag along same edge has no snap-back preview");
    release_pointer(&mut h, end);
    let floated_lower = h.app.viewport.dialog_rect.unwrap();
    assert!((floated_lower.min - lower).length() < 4.0, "stays dragged down along Browser: {lower:?} -> {floated_lower:?}");
    assert_eq!(h.app.preferences.dialog_side, "left");

    // Drag to the center: floats there without changing the remembered left side.
    let center = egui::pos2(760.0, 260.0);
    let floated_center = drop_dialog_at(&mut h, center);
    assert!((floated_center.min - center).length() < 4.0, "floats in center: {center:?} -> {floated_center:?}");
    assert_eq!(h.app.preferences.dialog_side, "left");

    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    h.step(&json!({"start": "solid.shell"})).unwrap();
    h.frames(8);
    let shell = h.app.viewport.dialog_rect.unwrap();
    assert!((shell.left() - left_docked.left()).abs() < 2.0, "next command opens docked left again: {left_docked:?} -> {shell:?}");
}

/// A left-docked command dialog moves right immediately when the Browser widens, keeping its gap.
#[test]
fn left_docked_dialog_follows_browser_width_changes() {
    use crate::scenario::Harness;
    use serde_json::json;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(6);

    let browser_before = left_browser_rect(&h.app);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(8);
    let rest = h.app.viewport.dialog_rect.unwrap();
    let docked_before = drop_dialog_at(&mut h, egui::pos2(browser_before.right() + 12.0, rest.top()));
    assert_eq!(h.app.preferences.dialog_side, "left");

    h.app
        .run_panel_command(
            "panel.resize",
            &json!({"target": {"type": "column", "id": "panel-column-browser"}, "size": {"width": 380, "height": 600}, "thickness_only": true}),
        )
        .unwrap();
    h.frames(6);
    let browser_after = left_browser_rect(&h.app);
    let docked_after = h.app.viewport.dialog_rect.unwrap();
    assert!(browser_after.right() > browser_before.right() + 40.0, "Browser widened: {browser_before:?} -> {browser_after:?}");
    assert!(docked_after.left() >= browser_after.right() - 0.5, "dialog cleared widened Browser: {browser_after:?} vs {docked_after:?}");
    assert!(docked_after.left() > docked_before.left() + 40.0, "dialog shifted right with Browser: {docked_before:?} -> {docked_after:?}");
}

/// With `dialog_side == "left"`, docking a specific tool beside the navigation bar still anchors
/// properly on the left side and keeps the global `dialog_side` as `"left"` for other tools.
#[test]
fn left_docked_dialog_works_with_navigation_bar_docking() {
    use crate::scenario::Harness;
    use serde_json::json;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    h.app.preferences.dialog_side = "left".into();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(6);

    let browser = left_browser_rect(&h.app);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(8);
    let rest = h.app.viewport.dialog_rect.unwrap();
    let bar = crate::scenario::rect_of("nav:outer").expect("the navigation bar");
    let docked = drop_dialog_at(&mut h, egui::pos2(bar.left() - rest.width() - 20.0, bar.bottom() - rest.height() - 10.0));
    assert!(
        (docked.right() - (bar.left() - 8.0)).abs() < 2.0 && (docked.bottom() - bar.bottom()).abs() < 2.0,
        "docked left of bar {bar:?}: {docked:?}"
    );
    assert_eq!(h.app.preferences.dialog_side, "left");

    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    h.step(&json!({"start": "solid.shell"})).unwrap();
    h.frames(8);
    let shell = h.app.viewport.dialog_rect.unwrap();
    assert!(shell.left() >= browser.right() - 0.5 && shell.left() <= browser.right() + 24.0, "other tool stays beside Browser: {shell:?}");
}

/// With `dialog_side == "left"`, dialogs stay inside a 640x480 viewport in both layout modes.
#[test]
fn dialog_side_left_fits_inside_640x480_viewport() {
    use crate::scenario::Harness;
    use serde_json::json;
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.app.preferences.dialog_side = "left".into();
        h.call("ui.resize", json!({"width": 640.0, "height": 480.0}));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.step(&json!({"start": "solid.extrude"})).unwrap();
        h.frames(8);
        let dialog = h.app.viewport.dialog_rect.unwrap();
        let viewport = h.app.viewport.rect.unwrap();
        assert!(viewport.expand(1.0).contains_rect(dialog), "{mode:?}: dialog {dialog:?} outside {viewport:?}");
    }
}

/// With `dialog_side == "left"`, a zero-size viewport does not panic.
#[test]
fn dialog_side_left_zero_size_viewport_does_not_panic() {
    use crate::scenario::Harness;
    use serde_json::json;
    let mut h = Harness::new();
    h.app.preferences.dialog_side = "left".into();
    h.call("ui.resize", json!({"width": 0.0, "height": 0.0}));
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_some());
}

/// With `dialog_side == "left"`, the Insert Part gallery opens at the same left edge as a
/// command dialog beside the Browser, and dragging it to the right edge remembers Right.
#[test]
fn parts_gallery_opens_at_same_left_edge_as_command_dialog() {
    use crate::scenario::Harness;
    use serde_json::json;
    let mut h = Harness::new();
    h.app.preferences.dialog_side = "left".into();
    h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    h.frames(6);

    let browser = left_browser_rect(&h.app);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(8);
    let dialog_left = h.app.viewport.dialog_rect.unwrap().left();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none());

    crate::parts_gallery::open(&mut h.app);
    h.frames(8);
    let gallery_id = egui::Id::unique("sc_parts_gallery");
    let gallery = h.ctx.memory(|m| m.area_rect(gallery_id)).expect("parts gallery rect");
    assert!((gallery.left() - dialog_left).abs() < 2.0, "gallery {gallery:?} should match dialog left {dialog_left}");
    assert!(gallery.left() >= browser.right() - 0.5, "gallery {gallery:?} clears Browser {browser:?}");

    // Drag the gallery near the right viewport edge: preview appears and drop restores Right.
    let vp = h.app.viewport.rect.unwrap();
    let from = gallery;
    let title = crate::scenario::handle_at("dialog:title").unwrap();
    let end = title + (egui::pos2(vp.right() - from.width() - 20.0, from.top() + 30.0) - from.min);
    h.call("ui.move", json!({"x": title.x, "y": title.y}));
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: title,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    h.frame();
    for step in 1..=8 {
        let p = title.lerp(end, step as f32 / 8.0);
        h.app.synthetic.push(egui::Event::PointerMoved(p));
        h.frame();
    }
    let preview = crate::scenario::rect_of("dialog:snap_preview").expect("right-edge snap preview while dragging gallery");
    assert!((preview.right() - vp.right()).abs() <= 24.0, "gallery right preview hugs edge {vp:?}: {preview:?}");
    release_pointer(&mut h, end);
    assert_eq!(h.app.preferences.dialog_side, "", "dragging gallery to right edge restores default right side");
}

/// With `dialog_side == "left"`, `NavigatorPosition::TopLeft`, and the Browser hidden, a
/// left-docked dialog starts below the top-left axis view instead of covering it.
#[test]
fn left_docked_dialog_clears_top_left_axis_view_when_browser_hidden() {
    use crate::scenario::Harness;
    use serde_json::json;
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.app.preferences.dialog_side = "left".into();
        h.app.preferences.navigator_position = crate::prefs::NavigatorPosition::TopLeft;
        h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
        h.frames(6);
        h.app.run_panel_command("panel.close", &json!({"target": {"type": "instance", "id": "browser"}})).unwrap();
        h.frames(6);
        assert!(crate::shell::left_panels(&h.app).is_empty(), "{mode:?}: Browser should be hidden");

        h.step(&json!({"start": "solid.extrude"})).unwrap();
        h.frames(8);
        let axis = h.app.viewport.layout.as_ref().unwrap().axis_view;
        let dialog = h.app.viewport.dialog_rect.unwrap();
        assert!(axis.is_positive(), "{mode:?}: top-left axis view should be visible");
        assert!(dialog.top() >= axis.bottom() - 0.5, "{mode:?}: dialog {dialog:?} should clear top-left axis view {axis:?}");
        assert!(!dialog.shrink(0.5).intersects(axis), "{mode:?}: dialog {dialog:?} must not overlap axis view {axis:?}");
    }
}
