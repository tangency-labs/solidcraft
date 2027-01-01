//! Views and panels opened in their own windows: each window is its own native viewport, with its
//! own keyboard and pointer input, drawn while the main window draws its frame.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;

use crate::dialogs::{Kind, face_sel};
use crate::scenario::Harness;

const WINDOW_SIZES: (egui::Vec2, egui::Vec2) = (egui::vec2(1600.0, 1000.0), egui::vec2(1000.0, 700.0));

type SearchBox = (egui::Rect, Option<egui::Id>);

thread_local! {
    /// Events waiting for each view window's next frame.
    static PENDING: RefCell<HashMap<egui::ViewportId, Vec<egui::Event>>> = RefCell::default();
    /// The view window that holds the keyboard (none: the main window).
    static FOCUSED: RefCell<Option<egui::ViewportId>> = const { RefCell::new(None) };
    /// The view windows drawn so far.
    static SEEN: RefCell<Vec<egui::ViewportId>> = RefCell::default();
    /// The sizes of the main window and of each view window.
    static SIZES: Cell<(egui::Vec2, egui::Vec2)> = const { Cell::new(WINDOW_SIZES) };
    /// Each view window's Search commands box: its place, and the top layer there.
    static SEARCH: RefCell<HashMap<egui::ViewportId, SearchBox>> = RefCell::default();
    /// The windows whose last frame drew the context menu.
    static MENU_IN: RefCell<Vec<egui::ViewportId>> = RefCell::default();
    /// The view windows whose last frame drew the open Search commands box.
    static SEARCH_IN: RefCell<Vec<egui::ViewportId>> = RefCell::default();
}

fn context_menu_area(ctx: &egui::Context) -> bool {
    crate::ui_kit::Menu::is_open(ctx, egui::Id::unique("sc_context_menu"))
}

/// Whether this window draws the open Search commands box; the closed field is on the layer behind.
fn search_box_open(ctx: &egui::Context) -> bool {
    let open = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("sc_sbox"));
    ctx.memory(|m| m.areas().visible_layer_ids().contains(&open))
}

/// Where the current window's Search commands box is, and the top layer at its middle.
fn search_box(ctx: &egui::Context) -> Option<SearchBox> {
    ctx.memory(|m| {
        let rect = m.area_rect(egui::Id::unique("sc_sbox"))?;
        Some((rect, m.layer_id_at(rect.center()).map(|layer| layer.id)))
    })
}

fn info(focused: bool) -> egui::ViewportInfo {
    egui::ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(focused), ..Default::default() }
}

/// What eframe does for an immediate viewport: a pass of the shared context with that window's
/// own input, inside the main window's frame.
fn install_renderer() {
    install_renderer_with_output(|_, _| {});
}

fn install_renderer_with_output(observe: impl Fn(egui::ViewportId, &egui::PlatformOutput) + 'static) {
    install_renderer_at(|_| {}, observe);
}

fn install_renderer_at(configure: impl Fn(&mut egui::ViewportInfo) + 'static, observe: impl Fn(egui::ViewportId, &egui::PlatformOutput) + 'static) {
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
        let id = viewport.ids.this;
        assert_eq!(viewport.builder.native_owner, Some(egui::ViewportId::ROOT), "immediate view has the main window as its owner");
        SEEN.with(|seen| {
            if !seen.borrow().contains(&id) {
                seen.borrow_mut().push(id);
            }
        });
        let focused = FOCUSED.with(|f| *f.borrow()) == Some(id);
        let mut raw = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZES.get().1)),
            time: Some(ctx.input(|i| i.time)),
            focused,
            events: PENDING.with(|p| p.borrow_mut().remove(&id).unwrap_or_default()),
            ..Default::default()
        };
        let mut view = info(focused);
        configure(&mut view);
        raw.viewports.insert(id, view);
        let mut cb = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(raw, |ui| {
            cb(ui);
            if let Some(found) = search_box(ui.ctx()) {
                SEARCH.with(|s| s.borrow_mut().insert(id, found));
            }
            for (windows, drawn) in [(&MENU_IN, context_menu_area(ui.ctx())), (&SEARCH_IN, search_box_open(ui.ctx()))] {
                windows.with(|m| {
                    let mut m = m.borrow_mut();
                    m.retain(|w| *w != id);
                    if drawn {
                        m.push(id);
                    }
                });
            }
        });
        observe(id, &out.platform_output);
        out.textures_delta.clear();
    });
}

/// A 20 mm box and `n` more views of it, each in its own window.
fn windows(n: usize) -> (Harness, Vec<egui::ViewportId>) {
    SEEN.with(|s| s.borrow_mut().clear());
    PENDING.with(|p| p.borrow_mut().clear());
    FOCUSED.with(|f| *f.borrow_mut() = None);
    SIZES.set(WINDOW_SIZES);
    SEARCH.with(|s| s.borrow_mut().clear());
    let mut h = Harness::new();
    h.ctx.set_embed_viewports(false);
    install_renderer();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    for _ in 0..n {
        let main = h.app.docs.views.active().id;
        let view = crate::documents::view_duplicate(&mut h.app, main).unwrap();
        h.app.run("tab.view.move_to_window", json!({"view": view})).unwrap();
    }
    for _ in 0..6 {
        frame(&mut h, Vec::new());
    }
    let children = SEEN.with(|s| s.borrow().clone());
    assert_eq!(children.len(), n, "each view has its own window");
    (h, children)
}

/// One frame of the main window, which draws every view window too. `root` goes to the main
/// window; events queued with [`send`] go to their window.
fn frame(h: &mut Harness, root: Vec<egui::Event>) {
    frame_output(h, root);
}

fn frame_output(h: &mut Harness, root: Vec<egui::Event>) -> egui::FullOutput {
    let focused = FOCUSED.with(|f| *f.borrow());
    let time = h.ctx.input(|i| i.time) + 1.0 / 60.0;
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZES.get().0)),
        time: Some(time),
        focused: focused.is_none(),
        events: root,
        ..Default::default()
    };
    raw.viewports.insert(egui::ViewportId::ROOT, info(focused.is_none()));
    for id in SEEN.with(|s| s.borrow().clone()) {
        raw.viewports.insert(id, info(focused == Some(id)));
    }
    h.app.raw_input_hook(&mut raw);
    let app = &mut h.app;
    let mut out = h.ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        crate::view_windows::prepare(app, ui.ctx());
        app.ui(ui);
        crate::view_windows::show(app, ui.ctx(), None);
    });
    out.textures_delta.clear();
    for (id, viewport) in out.viewport_output.iter().filter(|(id, _)| **id != egui::ViewportId::ROOT) {
        assert_eq!(viewport.builder.native_owner, Some(egui::ViewportId::ROOT), "deferred view has the main window as its owner");
        SEEN.with(|s| {
            if !s.borrow().contains(id) {
                s.borrow_mut().push(*id);
            }
        });
    }
    out
}

fn send(window: egui::ViewportId, events: Vec<egui::Event>) {
    PENDING.with(|p| p.borrow_mut().entry(window).or_default().extend(events));
}

/// A key pressed and released as a keyboard sends it: the press, its character, the release.
fn type_key(key: egui::Key, text: &str) -> Vec<egui::Event> {
    let press = |pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    vec![press(true), egui::Event::Text(text.into()), press(false)]
}

fn extrude_distance(h: &Harness) -> String {
    let d = h.app.dialog.as_ref().expect("the Extrude dialog is open");
    let Kind::Extrude { distance, .. } = &d.kind else { panic!("the Extrude dialog") };
    distance.clone()
}

/// E pressed in a window starts Extrude there; the face picked after it gives that window's
/// value box the keyboard, its value selected. The E that started the tool is typed nowhere.
fn extrude_key_then_pick(windows_open: usize, press_in: impl Fn(&[egui::ViewportId]) -> Option<egui::ViewportId>) {
    let (mut h, children) = windows(windows_open);
    let target = press_in(&children);
    let window = target.unwrap_or(egui::ViewportId::ROOT);
    let case = format!("{windows_open} view windows, keys in {window:?}");
    FOCUSED.with(|f| *f.borrow_mut() = target);
    frame(&mut h, Vec::new());
    assert!(h.app.dialog.is_none());
    let typed = |h: &mut Harness, events: Vec<egui::Event>| match target {
        Some(window) => {
            send(window, events);
            frame(h, Vec::new());
        }
        None => frame(h, events),
    };
    typed(&mut h, type_key(egui::Key::E, "e"));
    assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Extrude { .. })), "E starts Extrude ({case})");
    let left = h.ctx.input_for(window, |i| i.events.iter().filter(|e| matches!(e, egui::Event::Text(_))).count());
    assert_eq!(left, 0, "the shortcut's character is not left for a field ({case})");
    let initial = extrude_distance(&h);
    for _ in 0..3 {
        frame(&mut h, Vec::new());
    }
    let mut d = h.app.dialog.take().unwrap();
    let Some(face @ Sel::Face { .. }) = face_sel(&h.app.session, Vec3::new(10.0, 10.0, 20.0)) else { panic!("top face") };
    d.pick(&h.app.session, face);
    h.app.dialog = Some(d);
    for _ in 0..6 {
        frame(&mut h, Vec::new());
    }
    assert_eq!(extrude_distance(&h), initial, "nothing is typed by the pick ({case})");
    typed(&mut h, vec![egui::Event::Text("7".into())]);
    frame(&mut h, Vec::new());
    assert_eq!(extrude_distance(&h), "7", "typing after the pick replaces the distance in the window with the keyboard ({case})");
}

#[test]
fn a_shortcut_key_in_the_main_window_does_not_type_into_the_dialog_it_opens() {
    extrude_key_then_pick(0, |_| None);
}

#[test]
fn a_shortcut_key_with_one_view_window_does_not_type_into_the_dialog_it_opens() {
    extrude_key_then_pick(1, |w| Some(w[0]));
}

#[test]
fn a_shortcut_key_in_a_view_window_does_not_type_into_the_dialog_it_opens() {
    extrude_key_then_pick(2, |w| Some(w[1]));
    extrude_key_then_pick(2, |w| Some(w[0]));
}

#[test]
fn a_shortcut_key_in_the_main_window_with_view_windows_does_not_type_into_the_dialog_it_opens() {
    extrude_key_then_pick(2, |_| None);
}

/// #29141: the Keep level key is read in a popped-out model view that has the keyboard, as in the
/// main window (CodeRabbit on #31614).
#[test]
fn the_keep_level_key_is_read_in_a_view_window() {
    let (mut h, children) = windows(1);
    h.app.preferences.level_key = "K".into();
    FOCUSED.with(|f| *f.borrow_mut() = Some(children[0]));
    frame(&mut h, Vec::new());
    let held = |h: &Harness| crate::prefs::level_key::active(&h.app).held(&h.app, egui::Modifiers::NONE);
    let key =
        |pressed| egui::Event::Key { key: egui::Key::K, physical_key: Some(egui::Key::K), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    send(children[0], vec![key(true)]);
    frame(&mut h, Vec::new());
    assert!(held(&h), "K down in the view window");
    send(children[0], vec![key(false)]);
    frame(&mut h, Vec::new());
    assert!(!held(&h), "and up again");
}

/// Move a panel into its own window.
fn pop_out(h: &mut Harness, panel: &str) {
    let window = json!({"type": "window", "host": format!("{panel}-window"), "origin": {"x": 40, "y": 40},
        "return_to": {"zone": "left", "index": 0, "size": {"width": 280, "height": 600}, "collapsed": false}});
    h.app
        .run(
            "panel.popout",
            json!({"target": {"type": "instance", "id": panel},
                "destination": {"type": "new_section", "section": format!("{panel}-window"), "index": 0, "location": window,
                    "size": {"width": 360, "height": 520}}}),
        )
        .unwrap();
    for _ in 0..6 {
        frame(h, Vec::new());
    }
}

/// A 20 mm box with the Browser popped out into its own window, which holds the keyboard.
fn popped_out_browser() -> (Harness, egui::ViewportId) {
    SEEN.with(|s| s.borrow_mut().clear());
    PENDING.with(|p| p.borrow_mut().clear());
    MENU_IN.with(|m| m.borrow_mut().clear());
    FOCUSED.with(|f| *f.borrow_mut() = None);
    let mut h = Harness::new();
    h.ctx.set_embed_viewports(false);
    install_renderer();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    for _ in 0..3 {
        frame(&mut h, Vec::new());
    }
    pop_out(&mut h, "browser");
    let windows = SEEN.with(|s| s.borrow().clone());
    assert_eq!(windows.len(), 1, "the Browser has its own window");
    FOCUSED.with(|f| *f.borrow_mut() = Some(windows[0]));
    (h, windows[0])
}

/// Click down the window's rows until `focused`: a row was hit. False when none was.
fn click_a_row(h: &mut Harness, window: egui::ViewportId, x: f32, focused: impl Fn(&Harness) -> bool) -> bool {
    (0..60).any(|row| {
        let at = egui::pos2(x, 14.0 + 10.0 * row as f32);
        for events in [click(at, egui::PointerButton::Primary), release(at, egui::PointerButton::Primary), Vec::new()] {
            send(window, events);
            frame(h, Vec::new());
        }
        focused(h)
    })
}

/// Press `key` in the window that has the keyboard, let go a frame later as a hand does, and let the
/// view settle.
fn arrow_in(h: &mut Harness, window: egui::ViewportId, key: egui::Key, modifiers: egui::Modifiers) {
    let press = |pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    let down = vec![egui::Event::ModifiersChanged(modifiers), press(true)];
    let up = vec![press(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)];
    for events in [down, up] {
        if window == egui::ViewportId::ROOT {
            frame(h, events);
        } else {
            send(window, events);
            frame(h, Vec::new());
        }
    }
    for _ in 0..3 {
        frame(h, Vec::new());
    }
}

/// The camera of the view in the first view window.
fn child_camera(h: &Harness) -> solidcraft_viewport::Camera {
    h.app.docs.views.windows()[0].views.active().spec.expect("the view window's view has a camera").camera
}

/// The Browser in its own window has that window's keyboard only: the arrows pressed in the main
/// window still turn the view there, and Preferences open in the main window leaves the Browser its
/// keys.
#[test]
fn a_popped_out_browser_and_the_main_window_each_keep_their_own_keys() {
    let (mut h, browser) = popped_out_browser();
    h.app.preferences.navigation.look_at_anim = false;
    h.call("ui.prefs", json!({"open": "General"}));
    for _ in 0..3 {
        frame(&mut h, Vec::new());
    }
    let on_xy = |h: &Harness| h.app.tree.content.keyboard_in(browser).is_some() && format!("{:?}", h.app.session.selection).contains("XY");
    assert!(click_a_row(&mut h, browser, 80.0, on_xy), "a click on the XY plane's row gives the popped-out Browser the keyboard");
    let before = h.app.cam;
    arrow_in(&mut h, browser, egui::Key::ArrowDown, egui::Modifiers::NONE);
    assert!(h.app.prefs_window.shell.open);
    let selected = format!("{:?}", h.app.session.selection);
    assert!(selected.contains("XZ"), "Down goes to the next plane with Preferences open in the main window: {selected}");
    assert_eq!(h.app.cam, before, "and turns no view");
    h.app.prefs_window.shell.open = false;
    FOCUSED.with(|f| *f.borrow_mut() = None);
    frame(&mut h, Vec::new());
    assert!(!crate::browser::has_keyboard(&h.app, &h.ctx), "the main window's keys are not the Browser's");
    arrow_in(&mut h, egui::ViewportId::ROOT, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    assert!((h.app.cam.yaw - before.yaw).abs() > 0.1, "Left turns the main window's view");
}

/// A view window's keys are its own: the main window's Browser does not hold them back, and a
/// Browser among the window's own panels does. In clean view that Browser is gone, so the arrows
/// turn the view again.
#[test]
fn a_view_windows_arrows_belong_to_its_own_browser_or_its_view() {
    let (mut h, children) = windows(1);
    let child = children[0];
    h.app.preferences.navigation.look_at_anim = false;
    let row = crate::scenario::handle_at("row:Body1").expect("the main window's Browser row");
    frame(&mut h, click(row, egui::PointerButton::Primary));
    frame(&mut h, release(row, egui::PointerButton::Primary));
    frame(&mut h, Vec::new());
    assert!(h.app.tree.content.keyboard_in(egui::ViewportId::ROOT).is_some(), "the main window's Browser has its keyboard");
    FOCUSED.with(|f| *f.borrow_mut() = Some(child));
    frame(&mut h, Vec::new());
    let before = child_camera(&h);
    arrow_in(&mut h, child, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    assert!((child_camera(&h).yaw - before.yaw).abs() > 0.1, "Left turns the view window's view");

    let (_, window) = crate::documents::view_window_ids(&h.app)[0];
    h.app.run("tab.window.set_options", json!({"window": window, "panels": true})).unwrap();
    for _ in 0..8 {
        frame(&mut h, Vec::new());
    }
    let own = |h: &Harness| crate::view_windows::host_browser_focused(&h.app, 0, child);
    assert!(click_a_row(&mut h, child, 100.0, own), "a click on a row of the window's own Browser gives it the keyboard");
    let before = child_camera(&h);
    for modifiers in [egui::Modifiers::NONE, egui::Modifiers::SHIFT] {
        arrow_in(&mut h, child, egui::Key::ArrowUp, modifiers);
        assert_eq!(child_camera(&h), before, "the arrows are its Browser's now ({modifiers:?})");
    }

    // The first arrow is the view's, with no frame drawn in between.
    h.app.run("tab.window.clean", json!({"window": window, "on": true})).unwrap();
    let before = child_camera(&h);
    arrow_in(&mut h, child, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    assert!((child_camera(&h).yaw - before.yaw).abs() > 0.1, "Left turns the clean view");
    assert!(!own(&h), "clean view shows no Browser");

    h.app.run("tab.window.clean", json!({"window": window, "on": false})).unwrap();
    for _ in 0..8 {
        frame(&mut h, Vec::new());
    }
    assert!(click_a_row(&mut h, child, 100.0, own), "its Browser is back and takes the keyboard");
    h.app.run("tab.window.set_options", json!({"window": window, "panels": false})).unwrap();
    let before = child_camera(&h);
    arrow_in(&mut h, child, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    assert!((child_camera(&h).yaw - before.yaw).abs() > 0.1, "Left turns the view of the window without panels");
    assert!(!own(&h), "no panels, no Browser");
}

fn click(at: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
    let modifiers = egui::Modifiers::NONE;
    vec![egui::Event::PointerMoved(at), egui::Event::PointerButton { pos: at, button, pressed: true, modifiers }]
}

fn release(at: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
    vec![egui::Event::PointerButton { pos: at, button, pressed: false, modifiers: egui::Modifiers::NONE }]
}

/// Right-click the window's rows from the top until one opens a menu that `wanted` takes; Esc
/// closes the others. False when none does.
fn right_click_rows(h: &mut Harness, window: egui::ViewportId, wanted: impl Fn(&Harness) -> bool) -> bool {
    for row in 0..30 {
        let at = egui::pos2(80.0, 14.0 + 14.0 * row as f32);
        send(window, click(at, egui::PointerButton::Secondary));
        frame(h, Vec::new());
        send(window, release(at, egui::PointerButton::Secondary));
        frame(h, Vec::new());
        frame(h, Vec::new());
        if h.app.viewport.context_menu.is_some() {
            if wanted(h) {
                return true;
            }
            send(window, type_key(egui::Key::Escape, ""));
            frame(h, Vec::new());
        }
    }
    false
}

/// A right-click on a row of the Browser popped out into its own window opens the row's menu, and
/// that window draws it, not the main window (#19364).
#[test]
fn a_right_click_in_the_popped_out_browser_opens_its_menu_in_that_window() {
    let (mut h, browser) = popped_out_browser();
    assert!(right_click_rows(&mut h, browser, |_| true), "a right-click on a row opens its menu");
    assert_eq!(MENU_IN.with(|m| m.borrow().clone()), vec![browser], "the Browser's window draws its menu");
    assert!(!context_menu_area(&h.ctx), "the main window does not draw it");
    // A click in the main window closes it.
    frame(&mut h, click(egui::pos2(800.0, 500.0), egui::PointerButton::Primary));
    frame(&mut h, Vec::new());
    assert!(h.app.viewport.context_menu.is_none(), "a click elsewhere closes the menu");
}

#[test]
fn a_collapsed_native_assistant_header_opens_an_interactive_export_dialog() {
    use egui::accesskit::{Action, Role, Toggled};
    use solidcraft_engine::panels::InstanceId;
    use std::rc::Rc;

    SEEN.with(|seen| seen.borrow_mut().clear());
    PENDING.with(|pending| pending.borrow_mut().clear());
    FOCUSED.with(|focused| *focused.borrow_mut() = None);
    let mut h = Harness::new();
    h.ctx.set_embed_viewports(false);
    h.app.home.open = false;
    h.app.preferences.language = "en".into();
    h.app.preferences.ai_features = true;
    h.app.preferences.agent_chat_popped = false;
    h.app.agent_chat.open = true;
    h.app.agent_chat.items.push(crate::agent_chat::Item::Agent { thought: false, text: "A retained conversation".into() });
    let controls = Rc::new(RefCell::new(HashMap::new()));
    let capture = controls.clone();
    let header = "Export conversation as Markdown…";
    let checkbox = "Include tool details";
    install_renderer_with_output(move |id, output| {
        let mut controls = capture.borrow_mut();
        controls.retain(|(window, _), _| *window != id);
        for (_, node) in output.accesskit_update.iter().flat_map(|update| &update.nodes) {
            let label = match (node.role(), node.label()) {
                (Role::Button, Some(label)) if label == header => header,
                (Role::CheckBox, Some(label)) if label == checkbox => checkbox,
                _ => continue,
            };
            if let Some(bounds) = node.bounds().filter(|bounds| bounds.x0 < bounds.x1 && bounds.y0 < bounds.y1)
                && node.supports_action(Action::Click)
            {
                let at = egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32);
                controls.insert((id, label), (at, node.toggled()));
            }
        }
    });

    for _ in 0..3 {
        frame(&mut h, Vec::new());
    }
    pop_out(&mut h, "assistant");
    h.app.run("panel.collapse", json!({"target": {"type": "instance", "id": "assistant"}, "collapsed": true})).unwrap();
    let layout = h.app.panel_runtime().unwrap().layout().layout();
    let assistant = InstanceId::new("assistant").unwrap();
    assert!(layout.containing(&assistant).unwrap().collapsed, "the native header is the only Assistant surface");
    let windows = SEEN.with(|seen| seen.borrow().clone());
    let [window] = windows[..] else { panic!("the Assistant has exactly one native viewport: {windows:?}") };
    FOCUSED.with(|focused| *focused.borrow_mut() = Some(window));
    frame(&mut h, Vec::new());

    let click_control = |h: &mut Harness, label| {
        let (at, _) = controls.borrow().get(&(window, label)).copied().expect(label);
        send(window, click(at, egui::PointerButton::Primary));
        frame(h, Vec::new());
        send(window, release(at, egui::PointerButton::Primary));
        frame(h, Vec::new());
    };
    click_control(&mut h, header);
    for _ in 0..3 {
        frame(&mut h, Vec::new());
        assert!(!crate::ui_kit::Container::modal_input_blocked(&h.ctx), "the root viewport did not draw the native Assistant's modal");
    }
    let tools_checked = || controls.borrow().get(&(window, checkbox)).and_then(|(_, state)| *state);
    assert_eq!(tools_checked(), Some(Toggled::False));
    click_control(&mut h, checkbox);
    frame(&mut h, Vec::new());
    assert_eq!(tools_checked(), Some(Toggled::True));
    assert!(!h.app.file_picker_busy());

    send(window, type_key(egui::Key::Escape, ""));
    frame(&mut h, Vec::new());
    frame(&mut h, Vec::new());
    assert!(!controls.borrow().contains_key(&(window, checkbox)), "Escape closes the modal in its own viewport");
    assert_eq!(h.app.agent_chat.items.len(), 1);
}

/// The popped-out Browser's menu closes on a click in another popped-out panel's window, as it
/// does on a click in the main window.
#[test]
fn a_click_in_another_popped_out_panel_closes_the_browsers_menu() {
    let (mut h, browser) = popped_out_browser();
    pop_out(&mut h, "history");
    let history = SEEN.with(|s| s.borrow().iter().copied().find(|w| *w != browser)).expect("History has its own window");
    assert!(right_click_rows(&mut h, browser, |_| true), "a right-click on a row opens its menu");
    let at = egui::pos2(200.0, 200.0);
    send(history, click(at, egui::PointerButton::Primary));
    frame(&mut h, Vec::new());
    send(history, release(at, egui::PointerButton::Primary));
    frame(&mut h, Vec::new());
    assert!(h.app.viewport.context_menu.is_none(), "a click in the History window closes the menu");
}

/// The native controls resize the window without running the bottom dock actions (#36269).
#[test]
fn history_window_resizes_independently_of_the_bottom_dock() {
    SIZES.set(WINDOW_SIZES);
    use crate::panel_runtime::{HostControlTarget, HostPointerTarget, timeline_tall};
    use egui::accesskit::Role;
    use solidcraft_engine::panels::{ControlId, InstanceId, Zone};
    use std::rc::Rc;

    const VIEW_BUTTONS: [&str; 3] = ["settings", "timeline-expand", "timeline-collapse"];

    SEEN.with(|seen| seen.borrow_mut().clear());
    PENDING.with(|pending| pending.borrow_mut().clear());
    FOCUSED.with(|focused| *focused.borrow_mut() = None);
    let mut h = Harness::new();
    h.ctx.set_embed_viewports(false);
    h.app.home.open = false;
    h.app.preferences.language = "en".into();
    h.app.preferences.history_in_browser = false;
    h.app.preferences.timeline_2d = false;
    h.app.ui.show_timeline = true;
    // Use the positions exposed to accessibility tools, including after a wrap.
    type Buttons = Vec<(String, egui::Pos2)>;
    let buttons: Rc<RefCell<HashMap<egui::ViewportId, Buttons>>> = Rc::default();
    let capture = buttons.clone();
    let grid_origin = egui::pos2(40.0, 60.0);
    let origin = Rc::new(Cell::new(grid_origin));
    let observed = origin.clone();
    let maximized = Rc::new(Cell::new(false));
    let full = maximized.clone();
    let position = move |view: &mut egui::ViewportInfo| {
        view.outer_rect = Some(egui::Rect::from_min_size(observed.get(), SIZES.get().1));
        view.maximized = Some(full.get());
    };
    install_renderer_at(position, move |id, output| {
        if let Some(update) = &output.accesskit_update {
            let named = update.nodes.iter().filter(|(_, node)| node.role() == Role::Button);
            let mut controls: Buttons = named
                .filter_map(|(_, node)| {
                    let b = node.bounds()?;
                    Some((node.label()?.to_owned(), egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)))
                })
                .collect();
            controls.sort_by(|(_, a), (_, b)| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
            capture.borrow_mut().insert(id, controls);
        }
    });
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let settle = |h: &mut Harness| {
        for _ in 0..6 {
            frame(h, Vec::new());
        }
    };
    settle(&mut h);

    let history = InstanceId::new("history").unwrap();
    let zone = |h: &Harness| h.app.panel_runtime().unwrap().layout().layout().containing(&history).unwrap().location.zone();
    // What the panel offers: its header buttons, and the rows of its menu for those the header leaves out.
    let offered = |h: &Harness| -> Vec<&'static str> {
        let presentation = h.app.panel_runtime().unwrap().instance_presentation(&history).unwrap();
        VIEW_BUTTONS.into_iter().filter(|id| presentation.actions.iter().any(|action| action.id.0 == *id)).collect()
    };
    let in_header = |h: &Harness| -> Vec<&'static str> {
        let controls = &h.app.universal_panel_frame().unwrap().controls;
        let target =
            |id: &str| HostControlTarget::Pointer(HostPointerTarget::HeaderAction { instance: history.clone(), action: ControlId::new(id).unwrap() });
        VIEW_BUTTONS.into_iter().filter(|id| controls.iter().any(|control| control.target == target(id))).collect()
    };
    let press = |h: &mut Harness, id: &str| {
        h.app.panel_content_action(&history, &ControlId::new(id).unwrap()).unwrap();
        settle(h);
    };

    assert_eq!(zone(&h), Zone::Bottom);
    assert_eq!(in_header(&h), ["timeline-expand"], "the 1D strip has the 2D button");
    press(&mut h, "timeline-expand");
    assert!(timeline_tall(&h.app), "which raises the row to the 2D Timeline");
    assert_eq!(in_header(&h), ["settings", "timeline-collapse"], "the 2D Timeline has its settings and the 1D button");
    press(&mut h, "timeline-collapse");
    assert!(!timeline_tall(&h.app), "which lowers the row to the strip");

    pop_out(&mut h, "history");
    h.app.refresh_panel_monitors(|| {
        vec![crate::panel_runtime::NativeMonitor {
            name: None,
            bounds: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0)),
            scale: 1.0,
            primary: true,
        }]
    });
    settle(&mut h);
    assert_eq!(zone(&h), Zone::Window);
    let windows = SEEN.with(|seen| seen.borrow().clone());
    let [window] = windows[..] else { panic!("History has exactly one window: {windows:?}") };
    let drawn = buttons.borrow().get(&window).cloned().unwrap_or_default();
    assert!(drawn.iter().any(|(name, _)| name == "Go to beginning"), "the window keeps the playback buttons: {drawn:?}");
    assert!(!drawn.iter().any(|(name, _)| name == "2D Timeline Settings"));
    assert!(offered(&h).is_empty(), "{:?}", offered(&h));

    let strip = "Show 1D Timeline";
    let grid = "Show 2D Timeline";
    let column = "Show Icon Column";
    let list = "Show History List";
    let controls =
        || buttons.borrow()[&window].iter().filter(|(s, _)| [strip, grid, column, list].contains(&s.as_str())).cloned().collect::<Vec<_>>();
    let targets = || controls().into_iter().map(|(label, _)| label).collect::<Vec<_>>();
    let change = |h: &mut Harness, slot: usize| {
        let at = controls()[slot].1;
        send(window, click(at, egui::PointerButton::Primary));
        frame(h, vec![]);
        send(window, release(at, egui::PointerButton::Primary));
        let out = frame_output(h, vec![]);
        let viewport = &out.viewport_output[&window];
        let size = viewport
            .commands
            .iter()
            .find_map(|command| match command {
                egui::ViewportCommand::InnerSize(size) => Some(*size),
                _ => None,
            })
            .expect("click resizes the native window");
        let position = viewport
            .commands
            .iter()
            .find_map(|command| match command {
                egui::ViewportCommand::OuterPosition(pos) => Some(*pos),
                _ => None,
            })
            .expect("the monitor is known");
        // A window manager can report the old dimensions for several frames.
        let before = targets();
        frame(h, vec![]);
        let delayed = frame_output(h, vec![]);
        assert_eq!(targets(), before);
        assert!(delayed.viewport_output[&window].builder.min_inner_size.unwrap().y <= size.y);
        // An intermediate size can already select the destination layout.
        SIZES.set((WINDOW_SIZES.0, size + egui::vec2(0.0, 8.0)));
        frame(h, vec![]);
        assert_eq!(targets(), before);
        maximized.set(false);
        origin.set(position);
        SIZES.set((WINDOW_SIZES.0, size));
        settle(h);
        (size, position)
    };
    assert_eq!(targets(), [strip, column, list]);
    assert!(controls().iter().all(|(_, at)| at.x > WINDOW_SIZES.1.x - 110.0 && at.y < 30.0));
    let minimum = frame_output(&mut h, vec![]).viewport_output[&window].builder.min_inner_size.unwrap();
    assert!(minimum.y >= crate::panel_runtime::native_window_chrome(&h.ctx, true) + 40.0);
    // The first switch must preserve the grid's normal placement even if it is maximized.
    maximized.set(true);
    SIZES.set((WINDOW_SIZES.0, egui::vec2(1920.0, 1080.0)));
    settle(&mut h);
    assert_eq!(change(&mut h, 0).0.y, minimum.y);
    assert_eq!(targets(), [grid, column, list]);
    // A fractional width must not wrap the last action onto another row.
    SIZES.set((WINDOW_SIZES.0, egui::vec2(870.02, minimum.y)));
    settle(&mut h);
    assert!(controls().iter().all(|(_, at)| at.y < 30.0));
    // Drag the strip taller, then visit the remaining eleven transitions.
    let custom = egui::vec2(870.0, minimum.y + 12.0);
    let strip_origin = egui::pos2(320.0, 840.0);
    origin.set(strip_origin);
    SIZES.set((WINDOW_SIZES.0, custom));
    settle(&mut h);
    let mut current = strip;
    let mut expected = [grid, column, list];
    let mut placements = HashMap::from([(grid, (WINDOW_SIZES.1, grid_origin)), (strip, (custom, strip_origin))]);
    for target in [list, grid, list, column, strip, column, list, strip, grid, column, grid] {
        let slot = expected.iter().position(|&s| s == target).unwrap();
        let (size, position) = change(&mut h, slot);
        expected[slot] = current;
        assert_eq!(targets(), expected, "from {current} to {target} at {size:?}");
        assert_eq!(*placements.entry(target).or_insert((size, position)), (size, position), "restored {target}");
        if target == column {
            assert!(size.y > size.x && !crate::timeline_left::names_fit(size.x));
            let wrapped = frame_output(&mut h, vec![]).viewport_output[&window].builder.min_inner_size.unwrap();
            assert!(wrapped.y >= minimum.y + 2.0 * crate::panel_runtime::native_window_chrome(&h.ctx, true));
        }
        current = target;
    }

    // Sketch Options remains the selected tab after editing ends. History is
    // presented in its place and must keep the return button in the same slot.
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    settle(&mut h);
    let sketch = json!({"type": "instance", "id": "sketch-options"});
    h.app.run("panel.move", json!({"target": sketch, "destination": {"type": "join_tab", "section": "history-window", "index": 1}})).unwrap();
    h.app.run("panel.activate", json!({"target": sketch})).unwrap();
    settle(&mut h);
    h.app.run("sketch.finish", json!({})).unwrap();
    settle(&mut h);
    assert_eq!(h.app.panel_runtime().unwrap().layout().layout().containing(&history).unwrap().active.0, "sketch-options");
    assert_eq!(targets(), [strip, column, list]);
    change(&mut h, 2);
    assert_eq!(targets(), [strip, column, grid]);

    // Closing the window docks History at the side `pop_out` names; a side list has no 2D view either.
    h.app.run("panel.native_close", json!({"target": {"type": "native_host", "id": "history-window"}})).unwrap();
    settle(&mut h);
    assert_eq!(zone(&h), Zone::Left);
    assert!(offered(&h).is_empty(), "{:?}", offered(&h));

    h.app.run("view.history_layout", json!({"dock": "bottom"})).unwrap();
    settle(&mut h);
    assert_eq!(zone(&h), Zone::Bottom);
    assert_eq!(offered(&h), VIEW_BUTTONS, "docked at the bottom, History has them again");
}

/// Find in Timeline picked in the popped-out Browser's menu brings the History panel to the front
/// of its tabs, as it does from the docked Browser: the pick runs once the panel layout is back with
/// the app.
#[test]
fn find_in_timeline_from_the_popped_out_browser_shows_the_history_tab() {
    let (mut h, browser) = popped_out_browser();
    h.app.preferences.history_in_browser = false;
    // History behind the render shots tab of the bottom dock.
    h.app
        .run("panel.move", json!({"target": {"type": "instance", "id": "history"}, "destination": {"type": "join_tab", "section": "panel-render-shots", "index": 1}}))
        .unwrap();
    frame(&mut h, Vec::new());
    let history_shown = |h: &Harness| {
        let layout = h.app.panel_runtime().unwrap().layout().layout();
        layout.sections.iter().any(|section| section.active.0 == "history" && !section.collapsed)
    };
    assert!(!history_shown(&h));
    let body_menu = |h: &Harness| matches!(h.app.menu.target, crate::context_menu::Target::Body { .. });
    assert!(right_click_rows(&mut h, browser, body_menu), "a body row opens its menu");
    let target = h.app.menu.target.clone();
    let rows = crate::context_menu::shown(&h.app, &target);
    let row = rows.iter().position(|item| item.id == "ui.menu.find_in").expect("the body menu has Find in");
    let steps = rows[..row].iter().filter(|item| item.enabled && !item.is_sep() && !item.is_heading()).count();
    assert_eq!(rows[row].children.first().map(|item| item.id.as_str()), Some("ui.findTimeline"), "a Browser row is already found there");
    send(browser, type_key(egui::Key::Home, ""));
    frame(&mut h, Vec::new());
    for _ in 0..steps {
        send(browser, type_key(egui::Key::ArrowDown, ""));
        frame(&mut h, Vec::new());
    }
    send(browser, type_key(egui::Key::ArrowRight, ""));
    frame(&mut h, Vec::new());
    send(browser, type_key(egui::Key::Enter, ""));
    frame(&mut h, Vec::new());
    frame(&mut h, Vec::new());
    assert!(h.app.viewport.context_menu.is_none(), "the pick closes the menu");
    assert!(history_shown(&h), "Find in Timeline brings the History tab to the front");
}

#[test]
fn a_macos_pop_out_window_keeps_its_native_frame_in_both_top_bar_modes_and_hides_the_traffic_lights_with_the_bar() {
    use crate::view_windows::{os_title_bar_is_custom, traffic_lights_hidden};
    use solidcraft_views::TopBar;
    // The OS window never changes with the mode, so it is never recreated (round corners, traffic lights).
    assert!(!os_title_bar_is_custom(true), "macOS keeps its frame and traffic lights");
    assert!(os_title_bar_is_custom(false), "other systems draw their own caption buttons");
    // The traffic lights follow an At top edge bar that has slid away; nothing else hides them.
    assert!(traffic_lights_hidden(true, TopBar::Edge, 0.0));
    assert!(!traffic_lights_hidden(true, TopBar::Edge, 0.01), "visible as soon as the bar starts to appear");
    assert!(!traffic_lights_hidden(true, TopBar::Always, 0.0));
    assert!(!traffic_lights_hidden(false, TopBar::Edge, 0.0));
}

#[test]
fn choosing_at_top_edge_in_a_pop_out_window_keeps_it_open_and_its_icons_drawn() {
    let (mut h, children) = windows(1);
    let (_, window) = crate::documents::view_window_ids(&h.app)[0];
    h.app.run("tab.window.set_options", json!({"window": window, "top_bar": "edge"})).unwrap();
    for _ in 0..8 {
        frame(&mut h, Vec::new());
    }
    assert_eq!(crate::documents::view_window_ids(&h.app).len(), 1, "the window is still open");
    assert_eq!(SEEN.with(|s| s.borrow().clone()), children, "no other window appeared");
    // The icon cache every window shares still draws.
    let mut out = h.ctx.run_ui(egui::RawInput::default(), |ui| {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(16.0, 16.0));
        crate::icons::paint_ink(ui.painter(), rect, "window_here", egui::Color32::WHITE);
    });
    assert!(out.shapes.iter().any(|s| matches!(s.shape, egui::Shape::Mesh(_))), "an icon still paints");
    out.textures_delta.clear();
}

/// The Search commands box in a view window (#26848): with the window's ribbon hidden, the window
/// draws no box, and revealing its ribbon leaves the main window's stored slot in place. The box
/// is then the top layer at its place: the view window's ribbon is a layer too, and covered it.
#[test]
fn a_view_window_draws_its_own_search_box_and_leaves_the_main_windows_in_place() {
    thread_local! {
        static BOX_SHAPES: RefCell<Vec<usize>> = RefCell::default();
        static ON_TOP: RefCell<Option<egui::Id>> = RefCell::default();
    }
    let (mut h, children) = windows(1);
    let child = children[0];
    let sbox = egui::Id::unique("sc_sbox");
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
        let id = viewport.ids.this;
        let mut raw = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
            time: Some(ctx.input(|i| i.time)),
            events: PENDING.with(|p| p.borrow_mut().remove(&id).unwrap_or_default()),
            ..Default::default()
        };
        raw.viewports.insert(id, info(false));
        let mut cb = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(raw, |ui| {
            cb(ui);
            let shapes = ui.ctx().graphics(|g| {
                [egui::Order::Background, egui::Order::Middle]
                    .into_iter()
                    .filter_map(|order| g.get(egui::LayerId::new(order, sbox)))
                    .map(|l| l.next_idx().0)
                    .sum()
            });
            BOX_SHAPES.with(|b| b.borrow_mut().push(shapes));
            let on_top = ui.ctx().memory(|m| m.area_rect(sbox).and_then(|rect| m.layer_id_at(rect.center()))).map(|layer| layer.id);
            ON_TOP.with(|t| *t.borrow_mut() = on_top);
        });
        out.textures_delta.clear();
    });
    let anchor = egui::Id::unique("sc_ribbon_search");
    frame(&mut h, Vec::new());
    let main_slot = h.ctx.data(|d| d.get_temp::<egui::Rect>(anchor));
    assert!(main_slot.is_some(), "the main window's ribbon has a Search commands slot");
    BOX_SHAPES.with(|b| b.borrow_mut().clear());
    frame(&mut h, Vec::new());
    assert_eq!(BOX_SHAPES.with(|b| b.borrow().clone()), vec![0], "a view window with its ribbon hidden draws no Search commands box");
    for i in 0..6 {
        send(child, vec![egui::Event::PointerMoved(egui::pos2(500.0, 20.0 + 4.0 * i as f32))]);
        frame(&mut h, Vec::new());
        assert_eq!(h.ctx.data(|d| d.get_temp::<egui::Rect>(anchor)), main_slot, "the view window's ribbon leaves the main window's slot in place");
    }
    assert!(BOX_SHAPES.with(|b| b.borrow().last().copied()).unwrap_or(0) > 0, "the revealed ribbon draws the view window's own box");
    assert_eq!(ON_TOP.with(|t| *t.borrow()), Some(sbox), "the revealed ribbon does not cover the box");
}

/// The Search commands field is on top and opens with a click in the main window and in a view
/// window, before the list was ever open and again once it has closed (#36861).
#[test]
fn the_search_field_is_on_top_and_clickable_in_every_window() {
    for sizes in [WINDOW_SIZES, (egui::vec2(760.0, 570.0), egui::vec2(720.0, 540.0))] {
        let (mut h, children) = windows(1);
        let child = children[0];
        let (_, window) = crate::documents::view_window_ids(&h.app)[0];
        h.app.run("tab.window.set_options", json!({"window": window, "ribbon": true, "ribbon_auto_hide": false})).unwrap();
        SIZES.set(sizes);
        for _ in 0..30 {
            frame(&mut h, Vec::new());
        }
        let on_top = |h: &Harness, when: &str| {
            for (name, found) in [("main", search_box(&h.ctx)), ("view", SEARCH.with(|s| s.borrow().get(&child).copied()))] {
                let (rect, top) = found.unwrap_or_else(|| panic!("the {name} window has a search box, {when}, {sizes:?}"));
                assert_eq!(top, Some(egui::Id::unique("sc_sbox")), "nothing covers the {name} window's box at {rect:?}, {when}, {sizes:?}");
            }
        };
        for target in [None, Some(child), None, Some(child)] {
            FOCUSED.with(|f| *f.borrow_mut() = target);
            let to = |h: &mut Harness, events: Vec<egui::Event>| match target {
                Some(window) => {
                    send(window, events);
                    frame(h, Vec::new());
                }
                None => frame(h, events),
            };
            on_top(&h, "closed");
            let field = match target {
                Some(window) => SEARCH.with(|s| s.borrow()[&window].0),
                None => search_box(&h.ctx).unwrap().0,
            };
            let pos = field.center();
            let button =
                |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            to(&mut h, vec![egui::Event::PointerMoved(pos)]);
            to(&mut h, vec![button(true)]);
            to(&mut h, vec![button(false)]);
            assert!(h.app.ui.palette_open, "a click on the field at {pos:?} opens the search in {target:?}, {sizes:?}");
            for _ in 0..12 {
                frame(&mut h, Vec::new());
            }
            on_top(&h, "open");
            let mut esc = type_key(egui::Key::Escape, "");
            esc.retain(|event| matches!(event, egui::Event::Key { .. }));
            to(&mut h, esc);
            assert!(!h.app.ui.palette_open, "Esc closes the search in {target:?}, {sizes:?}");
            for i in 0..12 {
                frame(&mut h, Vec::new());
                on_top(&h, &format!("{i} frames after closing"));
            }
        }
    }
}

/// A view window hands its own rings over as the main window does (#31696 review): a face asked
/// for while it was drawn (a refused-faces list's row in its dialog, Repair Part's face) is
/// ringed in it after its next logic, the main window's rings untouched, and the ring goes once a
/// drawing asks for nothing.
#[test]
fn a_view_window_rings_the_faces_its_own_drawing_asked_for() {
    let (mut h, _children) = windows(1);
    let ask = ("Body1".to_string(), 3, true);
    {
        let child = crate::view_windows::host_viewport_mut(&mut h.app, 0).expect("the view window");
        child.refused_ring_next.push(ask.clone());
        child.refused_ring_drawn = true;
    }
    frame(&mut h, Vec::new());
    let child = crate::view_windows::host_viewport_mut(&mut h.app, 0).expect("the view window");
    assert_eq!(child.refused_ring, vec![ask], "the view window rings what its drawing asked for");
    assert!(h.app.viewport.refused_ring.is_empty(), "the main window's rings are its own");
    frame(&mut h, Vec::new());
    let child = crate::view_windows::host_viewport_mut(&mut h.app, 0).expect("the view window");
    assert!(child.refused_ring.is_empty(), "its last drawing asked for nothing");
}

/// S opens Search commands only in the window that has the keyboard (#36860). A click or Esc in
/// another window closes it, S there opens it there, and it closes with its window.
#[test]
fn the_search_key_opens_the_box_in_its_own_window_only() {
    let (mut h, children) = windows(2);
    let root = egui::ViewportId::ROOT;
    let to = |h: &mut Harness, window: egui::ViewportId, events: Vec<egui::Event>| {
        FOCUSED.with(|f| *f.borrow_mut() = (window != root).then_some(window));
        frame(h, Vec::new());
        if window == root {
            frame(h, events);
        } else {
            send(window, events);
            frame(h, Vec::new());
        }
        for _ in 0..20 {
            frame(h, Vec::new());
        }
    };
    let shown = |h: &Harness| {
        let mut windows = SEARCH_IN.with(|m| m.borrow().clone());
        if search_box_open(&h.ctx) {
            windows.push(root);
        }
        windows
    };
    for window in [children[0], root, children[1]] {
        to(&mut h, window, type_key(egui::Key::S, "s"));
        assert!(h.app.ui.palette_open, "S opens the search in {window:?}");
        assert_eq!(shown(&h), vec![window], "only in the window with the keyboard");
        if window != root {
            send(window, vec![egui::Event::Text("fil".into())]);
        }
        frame(&mut h, if window == root { vec![egui::Event::Text("fil".into())] } else { Vec::new() });
        frame(&mut h, Vec::new());
        assert_eq!(h.app.sbox.text, "fil", "its field has the keyboard in {window:?}");
        to(&mut h, window, type_key(egui::Key::Escape, ""));
        assert!(!h.app.ui.palette_open && shown(&h).is_empty(), "Esc closes it in {window:?}");
    }
    for closes in [click(egui::pos2(500.0, 400.0), egui::PointerButton::Primary), type_key(egui::Key::Escape, "")] {
        to(&mut h, children[0], type_key(egui::Key::S, "s"));
        assert_eq!(shown(&h), vec![children[0]]);
        to(&mut h, children[1], closes);
        assert!(!h.app.ui.palette_open && shown(&h).is_empty(), "input in another window closes it");
    }
    // S in another window moves the open box there.
    to(&mut h, children[0], type_key(egui::Key::S, "s"));
    to(&mut h, children[1], type_key(egui::Key::S, "s"));
    assert_eq!(shown(&h), vec![children[1]], "S moves the open box");
    to(&mut h, children[1], type_key(egui::Key::Escape, ""));

    // In clean view the box takes Esc and a click first; the next Esc leaves clean view.
    let ids = crate::documents::view_window_ids(&h.app);
    let (tab, clean) = ids.into_iter().find(|(tab, id)| crate::view_windows::viewport_id(*tab, *id) == children[1]).unwrap();
    h.app.run("tab.window.clean", json!({"window": clean, "on": true})).unwrap();
    let is_clean = |h: &Harness| h.app.view_windows.clean.contains(&(tab, clean));
    for (opened, closes) in [
        (children[1], type_key(egui::Key::Escape, "")),
        (children[0], type_key(egui::Key::Escape, "")),
        (children[0], click(egui::pos2(500.0, 400.0), egui::PointerButton::Primary)),
    ] {
        to(&mut h, opened, type_key(egui::Key::S, "s"));
        assert_eq!(shown(&h), vec![opened]);
        to(&mut h, children[1], closes);
        assert!(!h.app.ui.palette_open && is_clean(&h), "it closes the box opened in {opened:?} and clean view stays");
    }
    to(&mut h, children[1], type_key(egui::Key::Escape, ""));
    assert!(!is_clean(&h), "Esc with no box open leaves clean view");

    to(&mut h, children[0], type_key(egui::Key::S, "s"));
    assert_eq!(shown(&h), vec![children[0]]);
    let ids = crate::documents::view_window_ids(&h.app);
    let (_, id) = ids.into_iter().find(|(tab, id)| crate::view_windows::viewport_id(*tab, *id) == children[0]).expect("the window is still open");
    h.app.run("tab.window.close", json!({"window": id})).unwrap();
    frame(&mut h, Vec::new());
    assert!(!h.app.ui.palette_open, "it closes with its window: {:?} of {:?}", h.app.sbox.window, crate::documents::view_window_ids(&h.app));
}
