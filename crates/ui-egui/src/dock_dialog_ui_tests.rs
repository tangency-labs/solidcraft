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

#[test]
fn dialog_side_left_opens_beside_browser_without_overlapping() {
    use crate::scenario::Harness;
    use serde_json::json;

    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
        h.call("ui.prefs", json!({"dialog_side": "left"}));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.step(&json!({"start": "solid.extrude"})).unwrap();
        h.frames(8);
        let dialog = h.app.viewport.dialog_rect.unwrap();
        let viewport = h.app.viewport.rect.unwrap();
        let left_panels = crate::shell::left_panels(&h.app);
        assert!(!left_panels.is_empty(), "mode={mode:?}: browser must be on the left");
        let browser_right = left_panels.iter().map(|r| r.right()).fold(f32::NEG_INFINITY, f32::max);
        let gap = crate::ui_kit::Container::for_layout(h.app.ui.layout, crate::ui_kit::Surface::Feature).gap();
        assert!(
            dialog.left() >= browser_right + gap - 1.0,
            "mode={mode:?}: dialog {dialog:?} overlapped left panels (browser_right={browser_right}, gap={gap})"
        );
        assert!(dialog.left() < viewport.center().x, "mode={mode:?}: dialog {dialog:?} should stay on the left half");
        assert!(viewport.expand(1.0).contains_rect(dialog), "mode={mode:?}: dialog {dialog:?} outside {viewport:?}");
    }
}

#[test]
fn sketch_options_and_sketch_dialogs_pin_right_of_browser_when_dialog_side_left() {
    use crate::scenario::Harness;
    use serde_json::json;

    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
        h.call("ui.prefs", json!({"dialog_side": "left"}));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(8);

        let viewport = h.app.viewport.rect.unwrap();
        let browser = h.app.shell.browser.unwrap();
        let palette = h.app.viewport.palette_rect.expect("sketch palette must be open during active sketch");
        assert!(palette.center().x < viewport.center().x, "mode={mode:?}: sketch palette {palette:?} must be on the left half of {viewport:?}");
        assert!(
            palette.left() >= browser.right() - 1.0,
            "mode={mode:?}: sketch palette {palette:?} must sit right of browser {browser:?} without overlap"
        );
        assert!(viewport.expand(1.0).contains_rect(palette), "mode={mode:?}: sketch palette {palette:?} outside {viewport:?}");

        h.step(&json!({"start": "sketch.project"})).unwrap();
        h.frames(8);

        let palette = h.app.viewport.palette_rect.expect("sketch palette must stay open while a sketch dialog runs");
        let dialog = h.app.viewport.dialog_rect.expect("sketch dialog must be open");
        let gap = crate::ui_kit::Container::for_layout(h.app.ui.layout, crate::ui_kit::Surface::Feature).gap();
        assert!(
            dialog.left() >= palette.right() + gap - 1.0,
            "mode={mode:?}: sketch dialog {dialog:?} must sit right of sketch palette {palette:?} (gap={gap})"
        );
        assert!(dialog.left() >= browser.right() - 1.0, "mode={mode:?}: sketch dialog {dialog:?} must not overlap browser {browser:?}");
        assert!(dialog.left() < viewport.center().x, "mode={mode:?}: sketch dialog {dialog:?} should stay on the left side");
        assert!(viewport.expand(1.0).contains_rect(dialog), "mode={mode:?}: sketch dialog {dialog:?} outside {viewport:?}");

        h.call("ui.prefs", json!({"dialog_side": "right"}));
        h.frames(8);

        let palette = h.app.viewport.palette_rect.expect("sketch palette must stay open after switching dialog_side");
        let dialog = h.app.viewport.dialog_rect.expect("sketch dialog must stay open after switching dialog_side");
        assert!(palette.center().x > viewport.center().x, "mode={mode:?}: sketch palette {palette:?} should return to right side of {viewport:?}");
        assert!(dialog.center().x > viewport.center().x, "mode={mode:?}: sketch dialog {dialog:?} should return to right side of {viewport:?}");
        assert!(dialog.right() <= palette.left() + 1.0, "mode={mode:?}: sketch dialog {dialog:?} should clear right sketch palette {palette:?}");
    }
}

#[test]
fn dialog_side_left_fits_inside_640x480_viewport() {
    use crate::scenario::Harness;
    use serde_json::json;

    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout": mode}));
        h.call("ui.resize", json!({"width": 640.0, "height": 480.0}));
        h.call("ui.prefs", json!({"dialog_side": "left"}));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.step(&json!({"start": "solid.extrude"})).unwrap();
        h.frames(8);
        let viewport = h.app.viewport.rect.unwrap();
        let dialog = h.app.viewport.dialog_rect.expect("extrude dialog should open at 640x480");
        assert!(dialog.is_finite() && dialog.is_positive(), "mode={mode:?}: invalid dialog rect {dialog:?}");
        assert!(viewport.expand(1.0).contains_rect(dialog), "mode={mode:?}: dialog {dialog:?} clipped outside 640x480 {viewport:?}");
        h.step(&json!({"widget": "Cancel"})).unwrap();

        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(8);
        h.step(&json!({"start": "sketch.project"})).unwrap();
        h.frames(8);
        let viewport = h.app.viewport.rect.unwrap();
        let dialog = h.app.viewport.dialog_rect.expect("sketch dialog should open at 640x480");
        assert!(dialog.is_finite() && dialog.is_positive(), "mode={mode:?}: invalid sketch dialog {dialog:?}");
        assert!(viewport.expand(1.0).contains_rect(dialog), "mode={mode:?}: sketch dialog {dialog:?} clipped outside 640x480 {viewport:?}");
        if let Some(palette) = h.app.viewport.palette_rect {
            assert!(viewport.expand(1.0).contains_rect(palette), "mode={mode:?}: sketch palette {palette:?} clipped outside 640x480 {viewport:?}");
        }
    }
}

#[test]
fn dialog_side_left_zero_size_viewport_does_not_panic() {
    use crate::scenario::Harness;
    use serde_json::json;

    let mut h = Harness::new();
    h.call("ui.prefs", json!({"dialog_side": "left"}));
    for empty in [egui::Rect::ZERO, egui::Rect::NOTHING] {
        let placed = crate::shell::dialog_placement(&h.app, empty, crate::frame::Side::Left);
        assert_eq!(placed, empty);
    }
    assert_eq!(crate::shell::dialog_max_width(crate::frame::Side::Left, f32::NAN, egui::Rect::NOTHING), crate::frame::DIALOG_MIN_W);

    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    assert!(h.app.dialog.is_some());
    h.app.viewport.rect = Some(egui::Rect::ZERO);
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::dialogs::show(&mut h.app, ui.ctx()));
    out.textures_delta.clear();
    assert!(h.app.dialog.is_some(), "zero-size guard should keep dialog intact without panicking");
}

#[test]
fn default_right_preserves_floating_sketch_options() {
    use crate::scenario::Harness;
    use serde_json::json;
    use solidcraft_engine::panels::{Destination, InstanceId, LayoutAction, Mutation, Point, SectionLocation, Size, Zone, next_section_id};

    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.frames(8);

    let instance = InstanceId::new(crate::sketch_palette::INSTANCE_ID).unwrap();
    let layout = h.app.panel_runtime().unwrap().layout().layout().clone();
    let section = next_section_id(&layout).unwrap();
    let destination = Destination::NewSection {
        section,
        index: layout.sections.len().saturating_sub(1),
        location: SectionLocation::Floating { origin: Point { x: 520.0, y: 200.0 } },
        size: Size { width: 260.0, height: 320.0 },
    };
    h.app
        .dispatch_panel_layout(LayoutAction::Apply {
            expected_revision: None,
            mutations: vec![Mutation::Move { instance: instance.clone(), destination }],
        })
        .unwrap();
    h.frames(6);

    let zone = h.app.panel_runtime().unwrap().layout().layout().containing(&instance).unwrap().location.zone();
    assert_eq!(zone, Zone::Floating, "default DialogSide::Right must keep manually floated Sketch options floating");
}

#[test]
fn default_right_preserves_left_docked_sketch_options_on_sketch_and_image_tool() {
    use crate::scenario::Harness;
    use serde_json::json;
    use solidcraft_engine::panels::{
        Destination, InstanceId, LayoutAction, Mutation, RelativePlacement, Size, Zone, next_column_id, next_section_id,
    };

    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    assert_eq!(h.app.preferences.dialog_side, crate::prefs::DialogSide::Right);

    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.frames(8);

    // User manually docks Sketch options on the left while Dialog side stays at the default Right.
    let instance = InstanceId::new(crate::sketch_palette::INSTANCE_ID).unwrap();
    let browser_id = InstanceId::new("browser").unwrap();
    let layout = h.app.panel_runtime().unwrap().layout().layout().clone();
    let browser = layout.containing(&browser_id).unwrap().clone();
    let destination = Destination::Relative {
        section: browser.id,
        placement: RelativePlacement::AfterColumn,
        new_section: next_section_id(&layout).unwrap(),
        new_column: Some(next_column_id(&layout).unwrap()),
        size: Size { width: 260.0, height: 320.0 },
    };
    h.app
        .dispatch_panel_layout(LayoutAction::Apply {
            expected_revision: None,
            mutations: vec![Mutation::Move { instance: instance.clone(), destination }],
        })
        .unwrap();
    h.frames(6);
    assert_eq!(
        h.app.panel_runtime().unwrap().layout().layout().containing(&instance).unwrap().location.zone(),
        Zone::Left,
        "setup: Sketch options should be docked on the left"
    );

    // Starting a new sketch must keep Sketch options docked on the left.
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(6);
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.frames(8);
    assert_eq!(
        h.app.panel_runtime().unwrap().layout().layout().containing(&instance).unwrap().location.zone(),
        Zone::Left,
        "default DialogSide::Right must keep left-docked Sketch options on the left on sketch start"
    );

    // Starting an image tool (Canvas) must also keep Sketch options docked on the left.
    crate::sketch_tools::start_image_placement(&mut h.app, "canvas.insert", "picture.png".into());
    h.frames(8);
    assert_eq!(
        h.app.panel_runtime().unwrap().layout().layout().containing(&instance).unwrap().location.zone(),
        Zone::Left,
        "default DialogSide::Right must keep left-docked Sketch options on the left when starting Canvas"
    );
}

#[test]
fn dialog_side_left_persists_sketch_options_across_new_session() {
    use crate::scenario::Harness;
    use serde_json::json;
    use solidcraft_engine::panels::{InstanceId, Zone};

    // Session 1: change Dialog default position to Left without ever starting a sketch.
    let mut h1 = Harness::new();
    h1.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    h1.frames(4);
    assert_eq!(h1.app.preferences.dialog_side, crate::prefs::DialogSide::Right);
    h1.call("ui.prefs", json!({"dialog_side": "left"}));
    let saved = h1.app.prefs();

    // Session 2: fresh app state restored from saved preferences & panel layout before any sketch.
    let mut h2 = Harness::new();
    h2.app.load_prefs(&saved);
    h2.call("ui.resize", json!({"width": 1600.0, "height": 900.0}));
    h2.frames(6);
    assert_eq!(h2.app.preferences.dialog_side, crate::prefs::DialogSide::Left);

    h2.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h2.frames(8);

    let instance = InstanceId::new(crate::sketch_palette::INSTANCE_ID).unwrap();
    let zone = h2.app.panel_runtime().unwrap().layout().layout().containing(&instance).unwrap().location.zone();
    assert_eq!(zone, Zone::Left, "Sketch options must open on the left in a new session after saving Left");

    let browser = h2.app.shell.browser.unwrap();
    let palette = h2.app.viewport.palette_rect.expect("sketch palette must be open during active sketch");
    assert!(palette.left() >= browser.right() - 1.0, "sketch palette {palette:?} must sit right of browser {browser:?} in the new session");
}
