// Home and Fit frame what is shown now, and a middle-button double-click goes Home.
use crate::scenario::Harness;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::geom::prelude::*;
use solidcraft_viewport::StandardView;

/// A block drawn at the origin and extruded, then moved 500 mm along X: its sketch stays at the
/// origin, used by the extrude (so not drawn).
fn moved_block(h: &mut Harness) {
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 5})).unwrap();
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.app.run("solid.move", json!({"bodies": [body], "translate": [500, 0, 0]})).unwrap();
    h.app.preferences.look_at_anim = false;
    h.settle();
}

fn near_box(a: Aabb3, lo: [f64; 3], hi: [f64; 3]) {
    let (lo, hi) = (Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2]));
    assert!(a.min.dist(lo) < 1e-6 && a.max.dist(hi) < 1e-6, "{a:?} != {lo:?}..{hi:?}");
}

/// The camera Home gives: the iso view framing what is shown.
fn home(h: &Harness) -> solidcraft_viewport::Camera {
    let mut cam = h.app.cam;
    cam.set_view(StandardView::Iso);
    h.app.fitted(cam)
}

/// Somewhere in the view away from the model and the overlays.
fn spot(h: &Harness) -> egui::Pos2 {
    let d = h.app.viewport.layout.as_ref().unwrap().drawable;
    d.left_top() + egui::vec2(d.width() * 0.3, d.height() * 0.7)
}

fn same_cam(a: &solidcraft_viewport::Camera, b: &solidcraft_viewport::Camera) -> bool {
    a.target.dist(b.target) < 1e-6 && (a.distance - b.distance).abs() < 1e-6 && (a.yaw - b.yaw).abs() < 1e-9 && (a.pitch - b.pitch).abs() < 1e-9
}

#[test]
fn home_and_fit_frame_the_moved_body_not_its_old_place() {
    let mut h = Harness::new();
    moved_block(&mut h);
    near_box(crate::viewport::view_bounds(&h.app), [500., 0., 0.], [510., 10., 5.]);
    for view in ["home", "fit"] {
        h.app.cam.pan(300.0, 200.0, 500.0);
        h.app.animate_view(view);
        h.settle();
        // Near the body's centre (the fit leaves room for the palettes), not 250 mm away.
        assert!(h.app.cam.target.dist(Vec3::new(505.0, 5.0, 2.5)) < 5.0, "{view} centres the body: {:?}", h.app.cam.target);
        assert!(h.app.cam.distance < 200.0, "{view} frames 10 mm, not 510: {}", h.app.cam.distance);
    }
    // The orbit pivot over empty space (#464) is the centre of the same box.
    let pivot = crate::viewport::view_bounds(&h.app).center();
    assert!(pivot.dist(Vec3::new(505.0, 5.0, 2.5)) < 1e-6);
    // The Sketches folder hidden: an unused sketch no longer counts either.
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [-300, 0], "radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    near_box(crate::viewport::view_bounds(&h.app), [-305., -5., 0.], [510., 10., 5.]);
    h.app.session.visibility.hidden_folders.push("c0/sketches".into());
    near_box(crate::viewport::view_bounds(&h.app), [500., 0., 0.], [510., 10., 5.]);
}

#[test]
fn middle_double_click_goes_home_in_every_preset() {
    for preset in crate::prefs::NAV_PRESETS.iter().map(|p| p.id) {
        let mut h = Harness::new();
        h.call("ui.prefs", json!({"nav": preset}));
        moved_block(&mut h);
        h.app.cam.set_view(StandardView::Front);
        h.app.cam.pan(120.0, -80.0, 500.0);
        let p = spot(&h);
        h.call("ui.click", json!({"x": p.x, "y": p.y, "button": "middle", "double": true}));
        h.settle();
        let want = home(&h);
        assert!(same_cam(&h.app.cam, &want), "{preset}: {:?} != {:?}", h.app.cam, want);
        assert!(h.app.cam.target.dist(Vec3::new(505.0, 5.0, 2.5)) < 5.0, "{preset}: {:?}", h.app.cam.target);
    }
}

#[test]
fn middle_drags_and_single_clicks_do_not_go_home() {
    for preset in crate::prefs::NAV_PRESETS.iter().map(|p| p.id) {
        // A preset whose middle click centres the view (CATIA, #14589) moves the camera on a single
        // middle click on purpose; navigation.rs's tests and the catia_navigation_bindings
        // scenario cover it.
        if crate::prefs::nav_preset(preset).middle_click_centres {
            continue;
        }
        let mut h = Harness::new();
        h.call("ui.prefs", json!({"nav": preset}));
        moved_block(&mut h);
        h.app.cam.set_view(StandardView::Front);
        h.app.cam.pan(120.0, -80.0, 500.0);
        let p = spot(&h);
        // A middle drag (pan or orbit), then a click where it ended: a drag and one click.
        h.call("ui.drag", json!({"x0": p.x, "y0": p.y, "x1": p.x + 40.0, "y1": p.y + 25.0, "button": "middle", "steps": 4}));
        h.settle();
        let dragged = h.app.cam;
        let q = p + egui::vec2(40.0, 25.0);
        h.call("ui.click", json!({"x": q.x, "y": q.y, "button": "middle"}));
        h.settle();
        assert!(same_cam(&h.app.cam, &dragged), "{preset}: a drag and a click went home");
        // A left click and then a middle click are not a middle double-click.
        h.call("ui.click", json!({"x": q.x, "y": q.y}));
        h.call("ui.click", json!({"x": q.x, "y": q.y, "button": "middle"}));
        h.settle();
        assert!(same_cam(&h.app.cam, &dragged), "{preset}: left + middle went home");
    }
}

#[test]
fn middle_double_click_preference_fit_or_off() {
    let mut h = Harness::new();
    moved_block(&mut h);
    let bad = h.call("ui.prefs", json!({"middle_double_click": "zoom"}));
    assert!(bad.to_string().contains("middle_double_click"), "{bad}");
    assert_eq!(h.app.preferences.middle_double_click, "home");

    h.call("ui.prefs", json!({"middle_double_click": "fit"}));
    h.app.cam.set_view(StandardView::Front);
    h.app.cam.pan(120.0, -80.0, 500.0);
    let (yaw, pitch) = (h.app.cam.yaw, h.app.cam.pitch);
    let p = spot(&h);
    h.call("ui.click", json!({"x": p.x, "y": p.y, "button": "middle", "double": true}));
    h.settle();
    assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (yaw, pitch), "Fit keeps the orientation");
    assert!(h.app.cam.target.dist(Vec3::new(505.0, 5.0, 2.5)) < 5.0, "{:?}", h.app.cam.target);
    // Fit frames everything shown, not the selection.
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    h.app.run("select.set", json!({"items": [{"type": "body", "name": body}]})).unwrap();
    let fitted = h.app.cam;
    h.app.cam.pan(60.0, 0.0, 500.0);
    // Well after the last pair (a third click soon after a double-click is a triple-click).
    h.frames(60);
    h.call("ui.click", json!({"x": p.x, "y": p.y, "button": "middle", "double": true}));
    h.settle();
    assert!(same_cam(&h.app.cam, &fitted));

    h.call("ui.prefs", json!({"middle_double_click": "off"}));
    h.app.cam.pan(60.0, 0.0, 500.0);
    let moved = h.app.cam;
    h.frames(60);
    h.call("ui.click", json!({"x": p.x, "y": p.y, "button": "middle", "double": true}));
    h.settle();
    assert!(same_cam(&h.app.cam, &moved), "Off does nothing");
}

#[test]
fn view_bar_json_commands_apply_ui_state_without_dialogs_or_undo() {
    use crate::viewport::NavMode;
    let mut h = Harness::new();
    moved_block(&mut h);
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let camera = h.app.cam;
    for (tool, mode) in [("orbit", Some(NavMode::Orbit)), ("pan", Some(NavMode::Pan)), ("zoom", Some(NavMode::Zoom)), ("none", None)] {
        let r = h.call("engine.execute", json!({"command":"view.tool","params":{"tool":tool}}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(h.app.viewport.nav, mode);
    }
    for (index, style) in ["shaded_with_edges", "shaded", "wireframe", "shaded_with_hidden_edges"].into_iter().enumerate() {
        let r = h.call("engine.execute", json!({"command":"view.visual_style","params":{"style":style}}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(usize::from(h.app.ui.visual_style), index);
    }
    for id in ["view.tool.zoom", "view.spin", "view.grid", "view.ground_shadow", "view.navigation_bar"] {
        let key = if id == "view.navigation_bar" { "visible" } else { "on" };
        let state = |app: &crate::SolveApp| match id {
            "view.tool.zoom" => app.viewport.nav == Some(NavMode::Zoom),
            "view.spin" => app.viewport.spin,
            "view.grid" => app.ui.show_grid,
            "view.ground_shadow" => app.ui.ground_shadow,
            _ => app.ui.show_navigation_bar,
        };
        for on in [false, true] {
            h.app.run(id, json!({key:on})).unwrap();
            assert_eq!(state(&h.app), on);
            h.app.run(id, json!({key:on})).unwrap();
            assert_eq!(state(&h.app), on, "explicit is idempotent");
            h.app.run(id, json!({})).unwrap();
            assert_eq!(state(&h.app), !on);
        }
        let before = state(&h.app);
        for value in [json!(null), json!("false"), json!(0)] {
            assert!(h.app.run(id, json!({key:value})).is_err());
            assert_eq!(state(&h.app), before);
        }
    }
    h.app.run("view.spin", json!({"on":false})).unwrap();
    assert_eq!(h.app.cam, camera, "display commands must not trigger the control adapter's first-body fit");
    for (id, params) in [("view.tool", json!({"tool":"bad"})), ("view.visual_style", json!({"style":2}))] {
        let state = (h.app.viewport.nav, h.app.ui.visual_style);
        assert!(h.app.run(id, params).is_err());
        assert_eq!((h.app.viewport.nav, h.app.ui.visual_style), state);
    }
    assert!(h.app.dialog.is_none() && h.app.tool.is_none());
    assert_eq!(h.app.session.doc.to_json(), design);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn drag_to_zoom_shortcut_stops_on_key_release_without_editing_the_sketch() {
    use egui::{Event, Key, Modifiers, PointerButton, vec2};

    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0]]})).unwrap();
    h.app.start("sketch.line");
    h.settle();
    let cmd = crate::keymap::DRAG_ZOOM;
    assert!(crate::keymap::keys(&h.app, cmd).is_empty());
    let bind = h.call("ui.shortcut", json!({"command":cmd,"key":"Shift+F6"}));
    assert_eq!(bind["ok"], true, "{bind}");
    // Shift+F6 is assignable, but the built-in F6 Fit handler also sees it.
    h.app.cam.distance *= 1.5;
    let before = h.app.cam;
    let before_doc = h.app.session.doc.to_json();
    let before_undo = h.app.session.undo.len();
    let at = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()).to_screen(Vec3::ZERO).unwrap();
    let shifted = Modifiers::SHIFT;
    let plain = Modifiers::NONE;
    let key = |pressed, modifiers| Event::Key { key: Key::F6, physical_key: None, pressed, repeat: false, modifiers };
    let mouse = |pos, pressed, modifiers| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    let frame = |h: &mut Harness, modifiers, events: Vec<Event>| {
        h.frame_with(std::iter::once(Event::ModifiersChanged(modifiers)).chain(events).collect());
    };

    frame(&mut h, shifted, vec![Event::PointerMoved(at), key(true, shifted)]);
    assert_eq!(h.app.cam, before, "the assigned chord does not trigger Fit");
    assert!(h.app.viewport.nav.is_none(), "the key press does not latch Zoom");
    frame(&mut h, shifted, vec![mouse(at, true, shifted)]);
    let zoomed_at = at - vec2(0.0, 48.0);
    frame(&mut h, shifted, vec![Event::PointerMoved(zoomed_at)]);
    let zoomed = h.app.cam;
    assert!(zoomed.distance < before.distance, "an upward drag zooms in");
    assert_eq!(zoomed.back(), before.back());

    let after_release = zoomed_at - vec2(0.0, 48.0);
    frame(&mut h, plain, vec![Event::PointerMoved(after_release)]);
    assert_eq!(h.app.cam, zoomed, "releasing Shift breaks the chord and stops zoom");
    frame(&mut h, plain, vec![key(false, plain), mouse(after_release, false, plain)]);
    assert!(h.app.tool.as_ref().unwrap().pts.is_empty());
    assert_eq!(h.app.session.doc.to_json(), before_doc);
    assert_eq!(h.app.session.undo.len(), before_undo);

    // A stationary zoom press remains owned by navigation when the shortcut is released first.
    frame(&mut h, shifted, vec![Event::PointerMoved(at), key(true, shifted)]);
    frame(&mut h, shifted, vec![mouse(at, true, shifted)]);
    frame(&mut h, plain, vec![key(false, plain)]);
    frame(&mut h, plain, vec![mouse(at, false, plain)]);
    assert!(h.app.tool.as_ref().unwrap().pts.is_empty(), "the release does not place a line point");
    assert_eq!(h.app.cam, zoomed);

    h.frame();
    frame(&mut h, plain, vec![mouse(at, true, plain)]);
    frame(&mut h, plain, vec![mouse(at, false, plain)]);
    assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "the next ordinary click starts the line");
}

#[test]
fn navigation_bar_visibility_defaults_and_round_trips() {
    let mut h = Harness::new();
    moved_block(&mut h);
    assert!(h.app.ui.show_navigation_bar);
    assert!(crate::scenario::rect_of("nav:outer").is_some());
    h.call("engine.execute", json!({"command":"view.navigation_bar","params":{"visible":false}}));
    assert!(!h.app.ui.show_navigation_bar);
    assert!(!h.app.viewport.layout.as_ref().unwrap().navigation.is_positive());
    assert!(crate::scenario::rect_of("nav:outer").is_none());
    let mut restored = crate::SolveApp::new(Default::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    assert!(!restored.ui.show_navigation_bar);
    let mut old = crate::SolveApp::new(Default::default(), Default::default());
    old.load_prefs("{\"grid\":false}");
    assert!(old.ui.show_navigation_bar);
    h.app.start("view.navigation_bar");
    h.settle();
    assert!(h.app.ui.show_navigation_bar);
    assert!(crate::scenario::rect_of("nav:outer").is_some());
}

#[test]
fn navigation_bar_buttons_run_registered_commands() {
    let mut h = Harness::new();
    moved_block(&mut h);
    let undo = h.app.session.undo.len();
    let mut orbit_on = false;
    let mut zoom_on = false;
    h.call("ui.prefs", json!({"navigation_bar":{"slots":["orbit","pan","zoom","fit","home","visual_style","spin"]}}));
    for (slot, id) in [
        ("orbit", "view.tool"),
        ("orbit", "view.tool"),
        ("pan", "view.tool"),
        ("zoom", "view.tool.zoom"),
        ("zoom", "view.tool.zoom"),
        ("fit", "view.fit"),
        ("home", "view.home"),
        ("spin", "view.spin"),
    ] {
        let at = crate::scenario::handle_at(&format!("nav:slot:{slot}")).unwrap();
        let log = h.app.session.log.len();
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        let label = solidcraft_engine::find_command(id).unwrap().label;
        let echo = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language).format("ui.command_done", &[("command", label)]);
        assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "{id} was not run");
        if slot == "orbit" {
            orbit_on = !orbit_on;
            assert_eq!(h.app.viewport.nav, if orbit_on { Some(crate::viewport::NavMode::Orbit) } else { None });
        } else if slot == "zoom" {
            zoom_on = !zoom_on;
            assert_eq!(h.app.viewport.nav, if zoom_on { Some(crate::viewport::NavMode::Zoom) } else { None });
        }
    }
    let log = h.app.session.log.len();
    h.step(&json!({"click":{"handle":"nav:slot:visual_style"}})).unwrap();
    h.step(&json!({"click":{"handle":"nav:style:shaded"}})).unwrap();
    let label = solidcraft_engine::find_command("view.visual_style").unwrap().label;
    let echo = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language).format("ui.command_done", &[("command", label)]);
    assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo));
    assert_eq!(h.app.ui.visual_style, 1);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn fit_and_home_json_commands_preserve_design_framing() {
    let mut h = Harness::new();
    moved_block(&mut h);
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for command in ["view.fit", "view.home"] {
        h.app.cam.set_view(StandardView::Front);
        h.app.cam.pan(300.0, 200.0, 500.0);
        let direction = (h.app.cam.yaw, h.app.cam.pitch);
        let r = h.call("engine.execute", json!({"command":command,"params":{}}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(h.app.cam.target.dist(Vec3::new(505.0, 5.0, 2.5)) < 5.0);
        assert!(h.app.cam.distance < 200.0);
        if command == "view.fit" {
            assert_eq!((h.app.cam.yaw, h.app.cam.pitch), direction);
        } else {
            assert!(same_cam(&h.app.cam, &home(&h)));
        }
    }
    assert_eq!(h.app.session.doc.to_json(), design);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// #10091: Preferences › Navigation "Home and Fit size" is how much of the view the model fills
/// when Home and Fit (and an opened design or a navigator view change) frame it; 100 %, the
/// default, fills the room between the panels and the controls as before.
#[test]
fn home_fit_size_scales_the_framed_model() {
    let mut h = Harness::new();
    h.app.preferences.look_at_anim = false;
    moved_block(&mut h);
    assert_eq!(h.app.preferences.home_fit_size, 1.0, "fills the room by default");
    h.call("engine.execute", json!({"command":"view.home","params":{}}));
    h.frames(2);
    let tight = h.app.cam;
    h.call("ui.prefs", json!({"home_fit_size":0.8}));
    for command in ["view.home", "view.fit"] {
        h.call("engine.execute", json!({"command":command,"params":{}}));
        h.frames(2);
        assert!((h.app.cam.distance / tight.distance - 1.25).abs() < 0.02, "{command}: {} vs {}", h.app.cam.distance, tight.distance);
        assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (tight.yaw, tight.pitch), "{command}: the size only zooms");
    }
    for bad in [1.5, 0.05, 0.0, -1.0] {
        let r = h.call("ui.prefs", json!({"home_fit_size":bad}));
        assert_eq!(r["ok"], false, "{bad} is outside 10 %…100 %: {r}");
    }
    assert!((h.app.preferences.home_fit_size - 0.8).abs() < 1e-6);
    h.call("ui.prefs", json!({"open":"Navigation"}));
    h.call("ui.prefs", json!({"button":"defaults"}));
    assert_eq!(h.app.preferences.home_fit_size, 1.0, "Navigation defaults restore 100 %");
    h.call("ui.prefs", json!({"button":"cancel"}));
}

#[test]
fn fit_json_frames_selection_while_home_frames_everything() {
    let mut h = Harness::new();
    h.app.preferences.look_at_anim = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Near"})).unwrap();
    h.app.run("solid.box", json!({"corner":[500,0,0],"length":10,"width":10,"height":10,"body_name":"Far"})).unwrap();
    h.settle();
    h.app.run("select.set", json!({"items":[{"type":"body","name":"Near"}]})).unwrap();
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let r = h.call("engine.execute", json!({"command":"view.fit","params":{}}));
    assert_eq!(r["ok"], true, "{r}");
    let selected = h.app.cam;
    assert!(selected.target.dist(Vec3::new(5.0, 5.0, 5.0)) < 5.0);
    let r = h.call("engine.execute", json!({"command":"view.home","params":{}}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(h.app.cam.distance > selected.distance * 10.0);
    assert!(same_cam(&h.app.cam, &home(&h)));
    assert_eq!(h.app.session.doc.to_json(), design);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// #18507: End frames the selection as Fit (and F6) does, and Home goes to the home view. A focused
/// text field keeps both keys for its caret. They are ordinary shortcuts, so they can be cleared.
#[test]
fn end_fits_the_selection_and_home_goes_home_except_in_a_text_field() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.look_at_anim = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Near"})).unwrap();
    h.app.run("solid.box", json!({"corner":[500,0,0],"length":10,"width":10,"height":10,"body_name":"Far"})).unwrap();
    h.settle();
    assert_eq!(crate::keymap::keys(&h.app, "view.fit"), ["End"]);
    assert_eq!(crate::keymap::keys(&h.app, "view.home"), ["Home"]);
    h.app.run("select.set", json!({"items":[{"type":"body","name":"Near"}]})).unwrap();
    h.app.cam.set_view(StandardView::Front);
    h.app.cam.pan(300.0, 200.0, 500.0);
    let direction = (h.app.cam.yaw, h.app.cam.pitch);
    h.step(&json!({"key":"End"})).unwrap();
    h.settle();
    assert!(h.app.cam.target.dist(Vec3::new(5.0, 5.0, 5.0)) < 5.0, "End frames the selected box: {:?}", h.app.cam.target);
    assert_eq!((h.app.cam.yaw, h.app.cam.pitch), direction, "End keeps the orientation, as Fit does");
    let fitted = h.app.cam;
    h.app.cam.pan(60.0, 0.0, 500.0);
    h.step(&json!({"key":"F6"})).unwrap();
    h.settle();
    assert!(same_cam(&h.app.cam, &fitted), "F6 still fits");
    h.step(&json!({"key":"Home"})).unwrap();
    h.settle();
    assert!(same_cam(&h.app.cam, &home(&h)), "Home goes to the home view");

    // The command search's field has the keyboard: Home and End move its caret, not the view.
    h.call("ui.palette", json!({"text":"fit"}));
    h.frames(3);
    let field = egui::Id::unique("sc_sbox_text");
    let caret = |h: &Harness| egui::TextEdit::load_state(&h.ctx, field).and_then(|s| s.cursor.char_range()).map(|r| r.primary);
    h.app.cam.pan(60.0, 0.0, 500.0);
    let moved = h.app.cam;
    h.step(&json!({"key":"Home"})).unwrap();
    h.frames(2);
    assert_eq!(caret(&h), Some(egui::text::CCursor::new(0)), "Home moves the caret to the start");
    h.step(&json!({"key":"End"})).unwrap();
    h.frames(2);
    assert_eq!(caret(&h), Some(egui::text::CCursor::new(3)), "End moves the caret to the end");
    assert!(same_cam(&h.app.cam, &moved), "the view stays put while the field has the keys");
    h.call("ui.palette", json!({"open":false}));
    h.frames(2);
    // Any other focused field too: the Preferences search.
    h.call("ui.prefs", json!({"open":"General"}));
    h.frames(3);
    h.step(&json!({"text":"grid"})).unwrap();
    for key in ["Home", "End"] {
        h.step(&json!({"key":key})).unwrap();
        h.frames(2);
        assert!(same_cam(&h.app.cam, &moved), "{key} in the Preferences search leaves the view");
    }
    assert_eq!(h.app.prefs_window.shell.filter, "grid");
    h.call("ui.prefs", json!({"button":"cancel"}));
    h.frames(2);

    crate::keymap::bind(&mut h.app, "view.home", "", false).unwrap();
    h.step(&json!({"key":"Home"})).unwrap();
    h.settle();
    assert!(same_cam(&h.app.cam, &moved), "a cleared Home does nothing");
}

#[test]
fn navigation_bar_display_menu_runs_grid_and_shadow_commands() {
    let mut h = Harness::new();
    moved_block(&mut h);
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    for (label, id) in [("Grid", "view.grid"), ("Ground shadow", "view.ground_shadow")] {
        let before = if id == "view.grid" { h.app.ui.show_grid } else { h.app.ui.ground_shadow };
        let log = h.app.session.log.len();
        h.step(&json!({"widget":label})).unwrap();
        let after = if id == "view.grid" { h.app.ui.show_grid } else { h.app.ui.ground_shadow };
        assert_eq!(after, !before);
        let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
        let echo = tr!(language, "ui.command_done", command = language.label(crate::command_label(id)));
        assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "{id} was not run");
    }
}

/// The Browser tree panel closes from its own host menu, which left no way back; the View menu
/// and the Layout setting bring it back (#16058).
#[test]
fn the_view_menu_brings_the_browser_tree_back() {
    let mut h = Harness::new();
    moved_block(&mut h);
    // The tree is closed, as its own host menu closes it.
    h.app.ui.show_browser = false;
    h.settle();
    assert!(!crate::browser::panel_open(&h.app), "the tree starts closed");
    let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
    let echo = tr!(language, "ui.command_done", command = language.label(crate::command_label("view.browser")));
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    assert!(crate::scenario::rect_of("view:browser_tree").is_some(), "the View menu has the Browser tree row");
    for open in [true, false] {
        let log = h.app.session.log.len();
        h.step(&json!({"click":{"handle":"view:browser_tree"}})).unwrap();
        h.settle();
        assert_eq!(crate::browser::panel_open(&h.app), open, "the row turns the tree {open}");
        assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "the row runs the command: {echo}");
    }
    // The Layout setting brings the tree back as well.
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    h.call("ui.prefs", json!({"open":"Layout"}));
    h.frames(4);
    crate::prefs::reveal_preference(&mut h, "prefs:browser_tree");
    let log = h.app.session.log.len();
    h.step(&json!({"click":{"handle":"prefs:browser_tree"}})).unwrap();
    h.settle();
    assert!(crate::browser::panel_open(&h.app), "the Layout setting brings the tree back");
    assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "the setting runs the command: {echo}");
}

/// Whether the panel layout holds the Browser tree open, and how it is asked to be.
fn browser_layout_open(app: &crate::SolveApp) -> Option<bool> {
    app.panel_runtime()
        .and_then(|runtime| runtime.layout().layout().instances.iter().find(|panel| panel.id.0 == "browser").map(|panel| panel.requested_open))
}

/// The View menu row runs `view.browser` without parameters, which toggles the tree: two quick
/// toggles leave it open again, not closed (#16058).
#[test]
fn a_double_toggle_of_the_browser_tree_leaves_it_open() {
    let mut h = Harness::new();
    moved_block(&mut h);
    assert_eq!(browser_layout_open(&h.app), Some(true), "the tree starts open in the layout");
    // The tree closes.
    h.app.run("view.browser", json!({})).unwrap();
    assert!(!h.app.ui.show_browser, "the first toggle closes the tree");
    // The tree opens again: the second toggle reads the closed state, before the panels sync.
    h.app.run("view.browser", json!({})).unwrap();
    assert!(h.app.ui.show_browser, "the second toggle leaves the tree open");
    assert_eq!(browser_layout_open(&h.app), Some(true), "the layout holds it open again");
    assert!(crate::browser::panel_open(&h.app), "the tree is open again");
}

/// The shared navigation menu retains manufacturing visibility after the menu migration.
#[test]
fn navigation_bar_display_menu_toggles_manufacturing_intent() {
    let mut h = Harness::new();
    moved_block(&mut h);
    let before = serde_json::to_value(&h.app.session.doc).unwrap();
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    for visible in [true, false] {
        h.step(&json!({"click":{"handle":"view:intent_shown"}})).unwrap();
        let module = h.app.navigation_placement(&h.ctx).unwrap();
        let display = crate::ui_kit::present::view_navigation::child(&module.root, "display").unwrap();
        let row = crate::ui_kit::present::view_navigation::child(display, "intent_shown").unwrap();
        match &row.kind {
            crate::ui_intent::NodeKind::Action(action) => assert_eq!(action.checked, Some(visible)),
            _ => panic!("manufacturing intent must be a Display action"),
        }
        assert_eq!(h.app.intent_shown.get(), visible);
        assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), before, "visibility must not change the design");
    }
}

/// The Design ribbon's Manufacturing group, the View menu and the Browser's eye are one setting:
/// `intent.show` sets and toggles it, and Setups... opens Document Settings, Manufacturing, while a
/// programmatic `intent.setups` opens nothing.
#[test]
fn the_manufacturing_group_shows_intent_and_opens_the_setups_without_a_dialog_from_a_call() {
    let mut h = Harness::new();
    assert!(!h.app.intent_shown.get());
    h.app.run("intent.show", json!({})).unwrap();
    assert!(h.app.intent_shown.get(), "no parameter toggles it on");
    h.app.run("intent.show", json!({"visible": false})).unwrap();
    assert!(!h.app.intent_shown.get(), "visible: false hides it");
    h.app.run("intent.show", json!({"visible": true})).unwrap();
    assert!(h.app.intent_shown.get(), "visible: true shows it");
    assert!(h.app.run("intent.show", json!({"nope": 1})).is_err(), "an unknown key is refused");
    // A call reads the setups and opens no window; the ribbon's button opens the window.
    let answer = h.app.run("intent.setups", json!({})).unwrap();
    assert!(answer.get("setups").is_some(), "{answer}");
    assert!(h.app.manufacturing_settings.is_none(), "a call opens no window");
    h.app.start("intent.setups");
    assert!(h.app.manufacturing_settings.is_some(), "Setups... opens the Manufacturing window");
}

/// A plate with a counterbore opening downwards, printed with +Z up, and an FDM setup: one print
/// bridge. Returns its first face, as `intent.list` names it.
fn plate_with_a_bridge(h: &mut Harness) -> String {
    h.app.run("solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
    h.app
        .run(
            "solid.hole",
            json!({"diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 4, "position": [15, 15, 0], "direction": [0, 0, 1]}),
        )
        .unwrap();
    h.app.run("intent.setup.add", json!({"name": "FDM", "process": "fdm"})).unwrap();
    let items = h.app.run("intent.list", json!({})).unwrap();
    items["items"][0]["target"][0].as_str().unwrap_or_default().to_string()
}

/// A manufacturing intent item is picked in the Browser, has an item menu of its own (state, style,
/// Delete: each an `intent.set`, never a dialog) and shows its style; the Print bridges tool can set
/// the style of each pick too.
#[test]
fn an_intent_item_has_its_own_menu_style_and_pick() {
    use crate::context_menu::{Target, items, run_item};
    let mut h = Harness::new();
    let face = plate_with_a_bridge(&mut h);
    let entry = crate::dialogs_intent::computed(&h.app).entries[0].clone();
    let pick = crate::browser::IntentPick::of(&entry);
    assert_eq!((pick.kind.as_str(), pick.face.as_str()), ("print_bridge", face.as_str()));
    let target = Target::IntentItem { kind: pick.kind.clone(), body: pick.body.clone(), face: pick.face.clone() };
    // The menu: the three states, the two styles, Show/Hide and Delete, as `intent.set` calls.
    let menu = items(&h.app, &target);
    let labels: Vec<&str> = menu.iter().filter(|i| !i.is_sep()).map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Auto", "On", "Off", "Criss-cross", "Floor", "Show/Hide", "Delete"], "{labels:?}");
    assert!(menu.iter().filter(|i| !i.is_sep()).all(|i| i.id == "intent.set" && i.params.is_some()));
    let checked = |menu: &[crate::ui_kit::Item], label: &str| menu.iter().find(|i| i.label == label).and_then(|i| i.checked);
    assert_eq!((checked(&menu, "Auto"), checked(&menu, "Criss-cross"), checked(&menu, "Floor")), (Some(true), Some(true), Some(false)));
    assert!(!menu.iter().find(|i| i.label == "Delete").is_some_and(|i| i.enabled), "nothing is saved for it yet: nothing to delete");
    // Floor, then Off, through the menu: the item says so, and no dialog opens.
    let floor = menu.iter().find(|i| i.label == "Floor").unwrap().clone();
    run_item(&mut h.app, &floor, egui::pos2(0.0, 0.0));
    let listed = h.app.run("intent.list", json!({})).unwrap();
    assert_eq!(listed["items"][0]["style"], "floor", "{listed}");
    let menu = items(&h.app, &target);
    let off = menu.iter().find(|i| i.label == "Off").unwrap().clone();
    run_item(&mut h.app, &off, egui::pos2(0.0, 0.0));
    let listed = h.app.run("intent.list", json!({})).unwrap();
    assert_eq!((listed["items"][0]["state"].as_str(), listed["items"][0]["style"].as_str()), (Some("off"), Some("floor")), "{listed}");
    assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "the menu runs commands and opens nothing");
    // Delete forgets the choices: auto and the default style again.
    let menu = items(&h.app, &target);
    let delete = menu.iter().find(|i| i.label == "Delete").unwrap().clone();
    assert!(delete.enabled);
    run_item(&mut h.app, &delete, egui::pos2(0.0, 0.0));
    let listed = h.app.run("intent.list", json!({})).unwrap();
    assert_eq!((listed["items"][0]["state"].as_str(), listed["items"][0]["style"].as_str()), (Some("auto"), Some("criss_cross")), "{listed}");
    // The Print bridges tool takes a style for each pick: Keep sends none, the others send theirs.
    let value = |style| crate::dialogs_intent::style_value(&h.app, &crate::dialogs_intent::Intent { state: 0, style });
    assert_eq!(
        (value(0), value(1), value(2)),
        (None, Some(json!({"mode": "fdm", "text": "criss_cross"})), Some(json!({"mode": "fdm", "text": "floor"})))
    );
    // A pick of the Browser row is remembered, and an item that is gone lets it go.
    h.app.tree.picked_intent = Some(pick);
    assert!(h.app.tree.picked_intent.is_some());
}

/// The item panel is a floating card: a modal dialog opening closes it, so it never draws under one.
#[test]
fn the_intent_item_panel_closes_when_a_dialog_opens() {
    let mut h = Harness::new();
    plate_with_a_bridge(&mut h);
    let entry = crate::dialogs_intent::computed(&h.app).entries[0].clone();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.tree.picked_intent = Some(crate::browser::IntentPick::of(&entry));
    h.frames(2);
    assert!(h.app.tree.picked_intent.is_some(), "the panel stays while nothing else opens");
    h.app.start("file.save_mesh");
    h.frames(3);
    assert!(h.app.tree.picked_intent.is_none(), "the panel closed under the dialog");
}

/// Save As Mesh says what the file includes in a line that wraps (no form row clips it to one line),
/// and the plain-design box sits under it: both are drawn, and the line is as wide as the dialog's body.
#[test]
fn save_as_mesh_shows_the_intent_line_in_full() {
    let mut h = Harness::new();
    plate_with_a_bridge(&mut h);
    h.app.intent_shown.set(true);
    h.app.start("file.save_mesh");
    h.frames(4);
    let line = crate::scenario::rect_of("dialog:hint:intent_export_line").expect("the dialog says the file includes the intent");
    let text = crate::export_intent::line(&h.app).expect("the line");
    assert!(text.contains("1 print bridge"), "{text}");
    assert!(line.width() > 100.0 && line.height() >= 10.0, "{line:?}");
}

/// The export asks the view as it is when the file is written, not as it was when the dialog
/// opened: turning the intent off (or on) after opening changes what is requested.
#[test]
fn save_as_mesh_follows_the_views_intent_switch_after_the_dialog_opens() {
    let mut h = Harness::new();
    plate_with_a_bridge(&mut h);
    h.app.intent_shown.set(true);
    h.app.run("select.set", json!({"items": [{"type": "body", "name": "Plate"}]})).unwrap();
    h.app.start("file.save_mesh");
    h.frames(4);
    let asks = |h: &Harness| {
        let d = h.app.dialog.as_ref().expect("the dialog is open");
        crate::dialogs::apply_commands(&h.app, d).expect("commands")[0].1.get("manufacturing_intent").cloned()
    };
    assert_eq!(asks(&h), Some(json!(true)));
    h.app.intent_shown.set(false);
    assert_eq!(asks(&h), None, "intent was turned off after the dialog opened");
    h.app.intent_shown.set(true);
    assert_eq!(asks(&h), Some(json!(true)));
}

/// Send uses the current view at apply time; the plain-design override wins in both views.
#[test]
fn send_to_slicer_follows_the_views_intent_switch_after_the_dialog_opens() {
    let mut h = Harness::new();
    plate_with_a_bridge(&mut h);
    h.app.intent_shown.set(true);
    h.app.run("select.set", json!({"items": [{"type": "body", "name": "Plate"}]})).unwrap();
    h.app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
    h.app.start("file.send_to_slicer");
    h.frames(4);
    {
        let d = h.app.dialog.as_mut().expect("the dialog is open");
        let crate::dialogs::Kind::SaveMesh(k) = &mut d.kind else { panic!("mesh dialog") };
        k.slicer = "prusa".into();
        k.copy = false;
    }
    for plain in [false, true] {
        let d = h.app.dialog.as_mut().unwrap();
        let crate::dialogs::Kind::SaveMesh(k) = &mut d.kind else { panic!("mesh dialog") };
        k.plain = plain;
        for shown in [false, true, false] {
            h.app.intent_shown.set(shown);
            let d = h.app.dialog.as_ref().unwrap();
            let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
            assert_eq!(commands[0].0, "file.send_to_slicer");
            assert_eq!(commands[0].1.get("manufacturing_intent").cloned(), (shown && !plain).then_some(json!(true)));
        }
    }
}

/// The intent is drawn whether the highlight is built fresh or taken from its cache (a zoom with
/// nothing hovered reuses it): the bridge does not disappear on the second frame.
#[test]
fn the_intent_is_drawn_on_the_cached_highlight_too() {
    let mut h = Harness::new();
    plate_with_a_bridge(&mut h);
    h.app.intent_shown.set(true);
    h.frames(3);
    let first = crate::viewport::build_highlight(&h.app);
    let again = crate::viewport::build_highlight(&h.app);
    assert!(!first.trans.is_empty(), "the intent is drawn");
    assert_eq!(first.trans.len(), again.trans.len(), "and again from the cache");
}

/// Whether the panel layout holds the History timeline open, and how it is asked to be.
fn timeline_layout_open(app: &crate::SolveApp) -> Option<bool> {
    app.panel_runtime()
        .and_then(|runtime| runtime.layout().layout().instances.iter().find(|panel| panel.id.0 == "history").map(|panel| panel.requested_open))
}

/// The History timeline bar closes from its own host menu, which left no way back; the View menu,
/// Preferences › Layout, `view.history_layout`, and Reset Layout (`layout.reset`) all restore it
/// (#25216).
#[test]
fn the_view_menu_and_layout_controls_bring_the_timeline_back() {
    let mut h = Harness::new();
    moved_block(&mut h);
    // Close the History timeline through the panel command, as its own host menu does.
    h.app.run("panel.close", json!({"target": {"type": "instance", "id": "history"}})).unwrap();
    h.settle();
    assert!(!crate::timeline::panel_open(&h.app), "the timeline starts closed");
    assert_eq!(timeline_layout_open(&h.app), Some(false));
    let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
    let echo = tr!(language, "ui.command_done", command = language.label(crate::command_label("view.timeline")));
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    assert!(crate::scenario::rect_of("view:timeline").is_some(), "the View menu has the History timeline row");
    for open in [true, false] {
        let log = h.app.session.log.len();
        h.step(&json!({"click":{"handle":"view:timeline"}})).unwrap();
        h.settle();
        assert_eq!(crate::timeline::panel_open(&h.app), open, "the row turns the timeline {open}");
        assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "the row runs the command: {echo}");
    }
    // The Layout preference brings the timeline back as well.
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    h.call("ui.prefs", json!({"open":"Layout"}));
    h.frames(4);
    crate::prefs::reveal_preference(&mut h, "prefs:timeline");
    let log = h.app.session.log.len();
    h.step(&json!({"click":{"handle":"prefs:timeline"}})).unwrap();
    h.settle();
    assert!(crate::timeline::panel_open(&h.app), "the Layout setting brings the timeline back");
    assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "the setting runs the command: {echo}");
}

/// Two quick `view.timeline` toggles leave the timeline open again, and `view.history_layout` and
/// `layout.reset` both restore a closed timeline (and clear History-in-Browser on reset) (#25216).
#[test]
fn timeline_toggle_history_layout_and_reset_layout_restore_a_closed_timeline() {
    let mut h = Harness::new();
    moved_block(&mut h);
    assert_eq!(timeline_layout_open(&h.app), Some(true), "the timeline starts open in the layout");

    // Double toggle reads the updated closed state before panels sync.
    h.app.run("view.timeline", json!({})).unwrap();
    assert!(!h.app.ui.show_timeline);
    h.app.run("view.timeline", json!({})).unwrap();
    assert!(h.app.ui.show_timeline);
    assert_eq!(timeline_layout_open(&h.app), Some(true));
    assert!(crate::timeline::panel_open(&h.app));

    // Close via panel.close, then reopen via `view.history_layout` with no params (Command Search).
    h.app.run("panel.close", json!({"target": {"type": "instance", "id": "history"}})).unwrap();
    h.settle();
    assert!(!crate::timeline::panel_open(&h.app));
    h.app.run("view.history_layout", json!({})).unwrap();
    h.settle();
    assert!(crate::timeline::panel_open(&h.app) && h.app.ui.show_timeline, "empty view.history_layout reopens a closed timeline");

    // Close again, then reopen and dock left via `view.history_layout {"dock": "left"}`.
    h.app.run("panel.close", json!({"target": {"type": "instance", "id": "history"}})).unwrap();
    h.settle();
    assert!(!crate::timeline::panel_open(&h.app));
    h.app.run("view.history_layout", json!({"dock": "left"})).unwrap();
    h.settle();
    assert!(crate::timeline::panel_open(&h.app) && h.app.ui.show_timeline, "docking view.history_layout reopens a closed timeline");

    // Close again, then restore via Reset Layout (`layout.reset`): syncs show_timeline back to true.
    h.app.run("panel.close", json!({"target": {"type": "instance", "id": "history"}})).unwrap();
    h.settle();
    assert!(!h.app.ui.show_timeline);
    assert!(!crate::panel_runtime::layout_preferences_view(&h.app).unwrap().default_matches);
    h.app.run("layout.reset", json!({})).unwrap();
    h.settle();
    assert!(crate::timeline::panel_open(&h.app) && h.app.ui.show_timeline, "layout.reset restores a closed timeline");

    // Switching History into the Browser enables Reset Layout, and layout.reset restores the bar
    // across built-in modelling workspaces (not only Classic).
    for workspace in ["solidcraft.classic", "solidcraft.modelling"] {
        h.app.run("layout.workspace.select", json!({"workspace": workspace})).unwrap();
        h.settle();
        h.app.run("view.history_layout", json!({"dock": "browser"})).unwrap();
        h.settle();
        assert!(h.app.preferences.history_in_browser && !crate::timeline::panel_open(&h.app), "{workspace}");
        assert!(!crate::panel_runtime::layout_preferences_view(&h.app).unwrap().default_matches, "{workspace}");
        h.app.run("layout.reset", json!({})).unwrap();
        h.settle();
        assert!(!h.app.preferences.history_in_browser && crate::timeline::panel_open(&h.app) && h.app.ui.show_timeline, "{workspace}");
    }

    // If the layout refuses to reopen History (for instance, in Render where History is
    // unavailable), `view.timeline` reports the failure and does not leave `show_timeline` true.
    h.app.run("panel.close", json!({"target": {"type": "instance", "id": "history"}})).unwrap();
    h.settle();
    h.call("ui.workspace", json!({"workspace": "render"}));
    h.settle();
    assert!(crate::render_workspace::active(&h.app) && !h.app.ui.show_timeline);
    let err = h.app.run("view.timeline", json!({"visible": true})).unwrap_err();
    assert!(!err.is_empty());
    assert!(!h.app.ui.show_timeline && !crate::timeline::panel_open(&h.app));
}

#[test]
fn origin_axes_display_menu_and_preferences_share_an_opt_in_setting() {
    let mut h = Harness::new();
    moved_block(&mut h);
    assert!(!h.app.preferences.origin_axes_across_view);
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let camera = h.app.cam;
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    for enabled in [true, false] {
        let log = h.app.session.log.len();
        h.step(&json!({"click":{"handle":"view:origin_axes_across_view"}})).unwrap();
        assert_eq!(h.app.preferences.origin_axes_across_view, enabled);
        let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
        let echo = tr!(language, "ui.command_done", command = language.label(crate::command_label("view.origin_axes_across_view")));
        assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "the Display menu runs the command");
    }
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    let result = h.call("engine.execute", json!({"command":"view.origin_axes_across_view","params":{"enabled":true}}));
    assert_eq!(result["ok"], true, "{result}");
    assert!(h.app.preferences.origin_axes_across_view);
    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    h.step(&json!({"click":{"handle":"view:origin_axes_across_view"}})).unwrap();
    assert!(!h.app.preferences.origin_axes_across_view, "the menu uses the value set by the control command");

    h.step(&json!({"click":{"handle":"nav:view"}})).unwrap();
    h.call("ui.prefs", json!({"open":"Design"}));
    h.app.prefs_window.shell.filter = "Origin axes".into();
    h.frames(5);
    crate::prefs::reveal_preference(&mut h, "prefs:origin_axes_across_view");
    h.step(&json!({"click":{"handle":"prefs:origin_axes_across_view"}})).unwrap();
    assert!(h.app.preferences.origin_axes_across_view);
    h.call("ui.prefs", json!({"button":"ok"}));
    let mut restored = crate::SolveApp::new(Default::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    assert!(restored.preferences.origin_axes_across_view, "opting in survives a settings reload");

    h.call("ui.prefs", json!({"open":"Design"}));
    h.call("ui.prefs", json!({"button":"defaults"}));
    assert!(!h.app.preferences.origin_axes_across_view, "Design reset restores short axes");
    h.call("ui.prefs", json!({"button":"ok"}));
    restored.load_prefs(&h.app.prefs());
    assert!(!restored.preferences.origin_axes_across_view);
    assert_eq!(h.app.cam, camera);
    assert_eq!(h.app.session.doc.to_json(), design);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.dialog.is_none() && h.app.tool.is_none());
}

#[test]
fn navigation_bar_toggle_slots_apply_commands_and_projection_compatibility() {
    let mut h = Harness::new();
    moved_block(&mut h);
    h.call("ui.prefs", json!({"navigation_bar":{"slots":["grid","ground_shadow","ambient_occlusion","projection"]}}));
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for slot in ["grid", "ground_shadow", "ambient_occlusion", "projection"] {
        let value = |app: &crate::SolveApp| match slot {
            "grid" => app.ui.show_grid,
            "ground_shadow" => app.ui.ground_shadow,
            "ambient_occlusion" => app.preferences.ambient_occlusion,
            _ => app.ui.perspective,
        };
        let before = value(&h.app);
        let log = h.app.session.log.len();
        h.step(&json!({"click":{"handle":format!("nav:slot:{slot}")}})).unwrap();
        assert_eq!(value(&h.app), !before, "{slot}");
        if slot != "projection" {
            let command = solidcraft_engine::find_command(&format!("view.{slot}")).unwrap();
            let echo = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language).format("ui.command_done", &[("command", command.label)]);
            assert!(h.app.session.log.iter().skip(log).any(|line| line == &echo), "{slot}");
        }
    }
    assert!(h.app.dialog.is_none() && h.app.tool.is_none());
    assert_eq!(h.app.session.doc.to_json(), design);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn navigation_bar_tool_radio_group_and_overflow_execute_in_list_order() {
    use crate::viewport::NavMode;
    let mut h = Harness::new();
    moved_block(&mut h);
    h.call("ui.prefs", json!({"navigation_bar":{"slots":["zoom","fit","pan","separator","orbit"]}}));
    for (slot, mode) in [("pan", Some(NavMode::Pan)), ("zoom", Some(NavMode::Zoom)), ("orbit", Some(NavMode::Orbit)), ("orbit", None)] {
        h.step(&json!({"click":{"handle":format!("nav:slot:{slot}")}})).unwrap();
        assert_eq!(h.app.viewport.nav, mode);
    }
    h.call("ui.prefs", json!({"navigation_bar":{"slots":["pan","fit","home","visual_style","display","grid","ground_shadow","ambient_occlusion","projection","spin","orbit","zoom"]}}));
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.call("ui.resize", json!({"width":300,"height":600}));
    h.settle();
    let bar = crate::scenario::rect_of("nav:outer").unwrap();
    assert_eq!(bar, h.app.viewport.layout.as_ref().unwrap().navigation);
    let metrics = crate::ui_kit::NavigationMetrics::for_size(crate::ui_kit::NavigationSize::Regular);
    assert_eq!(h.app.preferences.navigation_bar.size, crate::ui_kit::NavigationSize::Regular);
    assert_eq!(bar.height(), metrics.height());
    let more = crate::scenario::rect_of("nav:more").unwrap();
    assert_eq!(more.size(), egui::vec2(metrics.button, metrics.button));
    let visible: Vec<_> = crate::scenario::handles("nav:slot:").into_iter().map(|(id, _)| id).collect();
    assert!(!visible.is_empty() && visible.len() < h.app.preferences.navigation_bar.slots.len());
    assert_eq!(visible, h.app.preferences.navigation_bar.slots.iter().take(visible.len()).map(|id| format!("nav:slot:{id}")).collect::<Vec<_>>());
    for handle in &visible {
        let slot = crate::scenario::rect_of(handle).unwrap();
        assert_eq!(slot.center().y, more.center().y, "one row: {handle}");
        assert_eq!(slot.height(), metrics.button);
    }
    assert!(!visible.iter().any(|handle| handle == "nav:slot:zoom"), "the final slot folds into More");
    h.step(&json!({"click":{"handle":"nav:more"}})).unwrap();
    let all: Vec<_> = crate::scenario::handles("nav:slot:").into_iter().map(|(id, _)| id).collect();
    assert_eq!(all, h.app.preferences.navigation_bar.slots.iter().map(|id| format!("nav:slot:{id}")).collect::<Vec<_>>());
    assert!(all.len() > visible.len());
    h.step(&json!({"click":{"handle":"nav:slot:zoom"}})).unwrap();
    assert_eq!(h.app.viewport.nav, Some(NavMode::Zoom));
    assert!(crate::scenario::rect_of("nav:slot:zoom").is_none(), "choosing an action closes More");
}

#[test]
fn navigation_bar_look_at_keeps_the_active_sketch_fallback() {
    let mut h = Harness::new();
    h.app.preferences.look_at_anim = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.cam.set_view(StandardView::Iso);
    h.settle();
    let sketch = h.app.session.active_sketch;
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"nav:slot:look_at"}})).unwrap();
    assert!(h.app.cam.back().dist(Vec3::Z) < 1e-6);
    assert_eq!(h.app.session.active_sketch, sketch);
    assert_eq!(h.app.session.doc.to_json(), design);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// In the default orbit mode, orbit turns about the middle of the part of the view the panels
/// leave free, the middle Home moves the model to (#14651): straight after Home, an orbit keeps
/// that point still and turns the model about it, with the Browser shown and with it hidden.
/// Turning about the window's centre instead swung the model off to the side.
#[test]
fn orbit_after_home_turns_the_model_in_place_beside_the_browser() {
    for browser in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        moved_block(&mut h);
        h.app.ui.show_browser = browser;
        h.settle();
        assert_eq!(h.app.preferences.orbit_around, crate::prefs::OrbitAround::ViewCentre);
        assert_eq!(h.app.shell.browser.is_some(), browser, "exercise both Browser visibility states");
        h.app.animate_view("home");
        h.settle();
        let rect = h.app.viewport.rect.unwrap();
        // The pivot is the point Home centres the model on (the free view's middle, kept clear of the
        // navigation bar), so that is where the orbit must hold still; it is no longer `layout.middle` itself.
        let middle =
            crate::viewport_layout::framing_centre(h.app.cam, &crate::viewport::view_bounds(&h.app), h.app.viewport.layout.as_ref().unwrap())
                .unwrap();
        assert!(!crate::shell::covered(&h.app, middle), "the framing point is in free canvas");
        let proj = |h: &Harness| crate::viewport::projection(&h.app, rect);
        // The model's middle, and the point at the camera target's depth under the free view's middle.
        let centre = crate::viewport::view_bounds(&h.app).center();
        let (origin, dir) = proj(&h).ray(middle);
        let back = h.app.cam.back();
        let pivot = origin + dir * ((h.app.cam.target - origin).dot(back) / dir.dot(back));
        let before = proj(&h).to_screen(centre).unwrap();
        // Home moves the model to the free view's middle, as far as the compass and the
        // navigation bar leave room.
        let reach = before.distance(middle);
        assert!((before.x - middle.x).abs() < 1.0 && reach < 40.0, "browser {browser}: Home puts the model at {before:?}, the middle is {middle:?}");
        let (yaw, pitch) = (h.app.cam.yaw, h.app.cam.pitch);
        // Fusion's orbit (the default preset): Shift and the middle button.
        let p = spot(&h);
        h.call("ui.drag", json!({"x0": p.x, "y0": p.y, "x1": p.x + 60.0, "y1": p.y + 30.0, "button": "middle", "shift": true, "steps": 6}));
        h.settle();
        assert!((h.app.cam.yaw - yaw).abs() > 0.1 && (h.app.cam.pitch - pitch).abs() > 0.05, "browser {browser}: the drag orbits");
        let held = proj(&h).to_screen(pivot).unwrap();
        assert!(held.distance(middle) < 1.0, "browser {browser}: the free view's middle moved from {middle:?} to {held:?}");
        let after = proj(&h).to_screen(centre).unwrap();
        assert!(after.distance(middle) < reach + 1.0, "browser {browser}: the model's middle went from {before:?} to {after:?}");
    }
}

/// The default orbit pivot is exactly the screen point Home centres the model on, not the free view's middle,
/// which lies a few points off it because Home leaves room for the navigation bar (#14651): no drift after
/// Home, with the Browser shown and hidden.
#[test]
fn the_orbit_pivot_is_the_point_home_centres_on() {
    for browser in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        moved_block(&mut h);
        h.app.ui.show_browser = browser;
        h.settle();
        h.app.animate_view("home");
        h.settle();
        let rect = h.app.viewport.rect.unwrap();
        let proj = crate::viewport::projection(&h.app, rect);
        let centre = proj.to_screen(crate::viewport::view_bounds(&h.app).center()).unwrap();
        let layout = h.app.viewport.layout.as_ref().unwrap();
        let home = crate::viewport_layout::framing_centre(h.app.cam, &crate::viewport::view_bounds(&h.app), layout).unwrap();
        let pivot = crate::navigation::view_middle(&h.app, rect).unwrap_or(h.app.cam.target);
        let at = proj.to_screen(pivot).unwrap();
        assert!(at.distance(home) < 0.5, "browser {browser}: the pivot is at {at:?}, Home centres on {home:?}");
        assert!(at.distance(centre) < 1.5, "browser {browser}: Home left the model at {centre:?}, the pivot is at {at:?}");
    }
}

/// With the navigators' Fit on, an orbit drag straight after Home or Fit and continuous orbit
/// straight after Home keep the model's middle at its framed position, with the Browser shown
/// and hidden, in parallel and perspective views (#14651).
#[test]
fn orbit_after_the_navigators_home_turns_the_model_in_place() {
    for (browser, perspective) in [(true, false), (false, false), (true, true)] {
        let case = format!("browser {browser}, perspective {perspective}");
        let mut h = Harness::new();
        h.app.home.open = false;
        moved_block(&mut h);
        h.app.ui.show_browser = browser;
        h.app.ui.perspective = perspective;
        h.app.preferences.navigator_fit = true;
        h.settle();
        assert_eq!(h.app.preferences.orbit_around, crate::prefs::OrbitAround::ViewCentre);
        let rect = h.app.viewport.rect.unwrap();
        let proj = |h: &Harness| crate::viewport::projection(&h.app, rect);
        let centre = crate::viewport::view_bounds(&h.app).center();
        let frame = |h: &mut Harness, view: &str| {
            h.app.animate_view(view);
            h.settle();
            proj(h).to_screen(centre).unwrap()
        };
        let drag = |h: &mut Harness, view: &str| {
            let before = frame(h, view);
            let (yaw, pitch) = (h.app.cam.yaw, h.app.cam.pitch);
            // Fusion's orbit (the default preset): Shift and the middle button.
            let p = spot(h);
            h.call("ui.drag", json!({"x0": p.x, "y0": p.y, "x1": p.x + 60.0, "y1": p.y + 30.0, "button": "middle", "shift": true, "steps": 6}));
            h.settle();
            assert!((h.app.cam.yaw - yaw).abs() > 0.1 && (h.app.cam.pitch - pitch).abs() > 0.05, "{case}, {view}: the drag orbits");
            let after = proj(h).to_screen(centre).unwrap();
            assert!(after.distance(before) < 0.5, "{case}, {view}: the model's middle went from {before:?} to {after:?}");
        };
        drag(&mut h, "home");
        drag(&mut h, "fit");
        let before = frame(&mut h, "home");
        let yaw = h.app.cam.yaw;
        h.app.viewport.spin = true;
        h.frames(60);
        assert!(h.app.viewport.spin && (h.app.cam.yaw - yaw).abs() > 0.05, "{case}: the view spins");
        let after = proj(&h).to_screen(centre).unwrap();
        assert!(after.distance(before) < 0.5, "{case}: spinning, the model's middle went from {before:?} to {after:?}");
    }
}

/// Continuous orbit turns about the same point an orbit drag does: after a pan, the point the drag orbit
/// holds still (the view's middle) holds still through a spin too.
#[test]
fn spin_after_a_pan_holds_the_drag_orbit_pivot_still() {
    for (browser, perspective) in [(true, false), (false, false), (true, true)] {
        let case = format!("browser {browser}, perspective {perspective}");
        let mut h = Harness::new();
        h.app.home.open = false;
        moved_block(&mut h);
        h.app.ui.show_browser = browser;
        h.app.ui.perspective = perspective;
        h.settle();
        h.app.animate_view("home");
        h.settle();
        let p = spot(&h);
        // Middle button drag: pan in the default preset.
        h.call("ui.drag", json!({"x0": p.x, "y0": p.y, "x1": p.x + 90.0, "y1": p.y - 40.0, "button": "middle", "steps": 6}));
        h.settle();
        let rect = h.app.viewport.rect.unwrap();
        let proj = |h: &Harness| crate::viewport::projection(&h.app, rect);
        let pivot = crate::navigation::view_middle(&h.app, rect).unwrap_or(h.app.cam.target);
        let before = proj(&h).to_screen(pivot).unwrap();
        let yaw = h.app.cam.yaw;
        h.app.viewport.spin = true;
        h.frames(60);
        assert!(h.app.viewport.spin && (h.app.cam.yaw - yaw).abs() > 0.05, "{case}: the view spins");
        let after = proj(&h).to_screen(pivot).unwrap();
        assert!(after.distance(before) < 0.5, "{case}: spinning, the orbit pivot went from {before:?} to {after:?}");
    }
}

/// An orbit about the view's centre keeps the point it began with for the whole drag, also while
/// the view tilts up to the top view and then turns sideways there (#16091). Home's framing point
/// moves as the model's outline turns, and choosing the pivot again whenever it moved swung a wide,
/// flat model sideways out of the view. The pivot holds still on screen, with the Browser shown and
/// hidden, zoomed in and not.
#[test]
fn orbit_up_to_the_top_view_and_around_keeps_one_pivot() {
    for (browser, zoom) in [(true, 1.0), (true, 0.6), (false, 1.0), (false, 0.6)] {
        let case = format!("browser {browser}, zoom {zoom}");
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [-60, -20], "p1": [60, 20]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 3})).unwrap();
        h.app.preferences.look_at_anim = false;
        h.app.ui.show_browser = browser;
        h.settle();
        assert_eq!(h.app.preferences.orbit_around, crate::prefs::OrbitAround::ViewCentre);
        h.app.animate_view("home");
        h.settle();
        h.app.cam.zoom_at(zoom, None);
        h.settle();
        let rect = h.app.viewport.rect.unwrap();
        let proj = |h: &Harness| crate::viewport::projection(&h.app, rect);
        crate::navigation::orbit(&mut h.app, rect, 0.0, 0.0, None);
        let pivot = h.app.viewport.orbit_pivot.unwrap_or(h.app.cam.target);
        let held = proj(&h).to_screen(pivot).unwrap();
        for i in 0..400 {
            // Up to the top view's limit first, then sideways there.
            let (dx, dy) = if i < 100 { (0.0, 3.0) } else { (4.0, 0.0) };
            crate::navigation::orbit(&mut h.app, rect, dx, dy, None);
            assert_eq!(h.app.viewport.orbit_pivot.unwrap_or(h.app.cam.target), pivot, "{case}, step {i}: the pivot is chosen once");
            let at = proj(&h).to_screen(pivot).unwrap();
            assert!(at.distance(held) < 0.5, "{case}, step {i}: the pivot moved from {held:?} to {at:?}");
        }
        assert!(std::f64::consts::FRAC_PI_2 - h.app.cam.pitch < 1e-3, "{case}: the drag reached the top view");
    }
}
