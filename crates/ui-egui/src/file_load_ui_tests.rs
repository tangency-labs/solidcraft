//! Opening a large design keeps the window alive: frames keep coming, the title bar still
//! moves the window, and the result is the synchronous open's. The design stays usable meanwhile
//! (a result lands after the person's edits), or waits behind a card with "Wait for files to open".

use egui::{Event, PointerButton, Pos2, RawInput, Rect, ViewportCommand, ViewportId, pos2, vec2};
use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;

/// The whole app in a headless 1600 x 1000 window with the custom title bar.
struct Win {
    ctx: egui::Context,
    app: SolveApp,
    time: f64,
    /// The window's size in points; a test that changes it moves the viewport's layout.
    size: egui::Vec2,
}

impl Win {
    fn new() -> Self {
        // Tests read the status lines and widget texts: install the host's catalogs first, so
        // every id resolves the same way whichever test this binary runs first.
        crate::i18n::install();
        let mut app = SolveApp::new(Session::default(), Default::default());
        app.custom_titlebar = true;
        let mut w = Win { ctx: crate::fonts::test_context(), app, time: 0.0, size: vec2(1600.0, 1000.0) };
        for _ in 0..3 {
            w.frame(vec![]);
        }
        w
    }

    /// One frame: the viewport commands it sent.
    fn frame(&mut self, events: Vec<Event>) -> Vec<ViewportCommand> {
        self.time += 1.0 / 60.0;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
        out.viewport_output.remove(&ViewportId::ROOT).map(|v| v.commands).unwrap_or_default()
    }

    /// The frames of a press-drag-release along `path`: the viewport commands they sent.
    fn gesture(&mut self, path: &[Pos2]) -> Vec<ViewportCommand> {
        let button = |p: Pos2, pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut events = vec![vec![Event::PointerMoved(path[0])], vec![button(path[0], true)]];
        events.extend(path[1..].iter().map(|p| vec![Event::PointerMoved(*p)]));
        events.push(vec![button(*path.last().unwrap(), false)]);
        events.into_iter().flat_map(|e| self.frame(e)).collect()
    }
}

/// A design whose timeline takes a while to rebuild: a plate with `n` posts joined and `n`
/// holes cut, saved into `dir`.
fn large_design(dir: &std::path::Path, n: usize) -> String {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 400, "width": 400, "height": 10, "corner": [-200, -200, 0]})).unwrap();
    for i in 0..n {
        let (x, y) = ((i % 12) as f64 * 30.0 - 165.0, (i / 12) as f64 * 30.0 - 165.0);
        s.execute("solid.cylinder", &json!({"radius": 6, "height": 20, "base": [x, y, 5], "operation": "join"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 2, "height": 40, "base": [x + 9.0, y + 9.0, -5], "operation": "cut"})).unwrap();
    }
    let path = dir.join("large.solidcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": path})).unwrap();
    path
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("solidcraft-file-load-{name}-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// What two sessions must agree on after opening the same file.
fn fingerprint(s: &Session) -> serde_json::Value {
    let world = s.world_state().unwrap();
    let bodies: Vec<_> = world.bodies.iter().map(|b| (b.name.clone(), b.mesh().triangles.len())).collect();
    let errors = s.model.results.iter().filter(|r| r.error.is_some()).count();
    let b = solidcraft_engine::view::bounds(s).unwrap();
    json!({
        "name": s.doc.name,
        "path": s.path,
        "features": s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
        "bodies": bodies,
        "errors": errors,
        "bounds": [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z],
        "dirty": s.is_dirty(),
    })
}

#[test]
fn the_window_keeps_drawing_and_moving_while_a_large_design_opens() {
    let dir = scratch("drag");
    let path = large_design(&dir, 4);
    let mut sync = solidcraft_engine_app::session();
    sync.execute("doc.open", &json!({"path": path})).unwrap();

    // The card over the design, with its Cancel: the design waits (Preferences > Wait for files).
    let mut w = Win::new();
    w.app.preferences.file_operations_wait = true;
    let blank = w.app.session.doc.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    w.app.file_load.worker_gate = Some((started_tx, release_rx));
    w.app.open_path_async(&path);
    // The deadline only bounds a broken test; responsiveness is proved by ordering, not time.
    let worker = started_rx.recv_timeout(std::time::Duration::from_secs(60)).expect("file worker started");
    assert_ne!(worker, std::thread::current().id(), "opening runs on another thread");
    for _ in 0..3 {
        w.frame(vec![]);
        assert!(w.app.file_load.busy(), "frames finish before the file worker is released");
        assert!(std::sync::Arc::ptr_eq(&w.app.session.doc, &blank), "the old design stays intact");
    }
    let bar = pos2(900.0, 17.0);
    let viewport = w.app.viewport.rect.map_or(pos2(800.0, 500.0), |r| r.center());
    let cmds = w.gesture(&[bar, bar + vec2(12.0, 4.0), bar + vec2(40.0, 10.0)]);
    assert!(cmds.iter().any(|c| matches!(c, ViewportCommand::StartDrag)), "the title bar drag was handled during the open");
    let cam = serde_json::to_value(w.app.cam).unwrap();
    w.gesture(&[viewport, viewport + vec2(30.0, 0.0), viewport + vec2(80.0, 20.0)]);
    assert_eq!(serde_json::to_value(w.app.cam).unwrap(), cam, "the design underneath took no camera input");
    assert!(w.app.tool.is_none());
    assert!(crate::scenario::handle_at("file_loading:cancel").is_some(), "the Opening overlay with Cancel was shown");
    assert!(w.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).is_err());
    assert!(w.app.file_load.busy(), "all window interactions completed before releasing the worker");
    assert!(std::sync::Arc::ptr_eq(&w.app.session.doc, &blank));
    release_tx.send(()).expect("release the file worker after window interactions");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while w.app.file_load.busy() && std::time::Instant::now() < deadline {
        w.frame(vec![]);
        std::thread::yield_now();
    }
    assert!(!w.app.file_load.busy(), "the released open finished");
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert!(!std::sync::Arc::ptr_eq(&w.app.session.doc, &blank));
    assert_eq!(fingerprint(&w.app.session), fingerprint(&sync), "the background open matches a synchronous one");
    assert_eq!(fingerprint(&w.app.session)["errors"], 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancel_stops_the_open_and_keeps_the_current_design() {
    let dir = scratch("cancel");
    let path = large_design(&dir, 4);
    // The card over the design, with its Cancel: the design waits (Preferences > Wait for files).
    let mut w = Win::new();
    w.app.preferences.file_operations_wait = true;
    w.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let current = w.app.session.doc.clone();
    // The worker waits before the third feature until Cancel: the load is certainly still
    // running when Cancel is clicked, on a fast machine or a slow one.
    w.app.file_load.hold_at = Some(2);
    w.app.open_path_async(&path);
    let began = std::time::Instant::now();
    while w.app.file_load.features().is_none_or(|(done, _)| done < 2) {
        assert!(began.elapsed() < std::time::Duration::from_secs(120), "the load reached the held feature");
        w.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    // The overlay (and any saved preview the worker sent) is laid out and shown.
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert!(w.app.file_load.busy());
    let cancel = crate::scenario::handle_at("file_loading:cancel").expect("the overlay's Cancel button");
    w.gesture(&[cancel]);
    assert!(!w.app.file_load.busy(), "Cancel gives the window back at once");
    for _ in 0..100_000 {
        if w.app.file_load.idle() {
            break;
        }
        w.frame(vec![]);
    }
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert!(std::sync::Arc::ptr_eq(&w.app.session.doc, &current), "the current design stays");
    assert_eq!(w.app.docs.count(), 1, "no tab was opened");
    assert!(w.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).is_ok(), "editing continues");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Update Links reads the linked designs again off the window thread (#5329): the overlay says
/// so and names the design being read, the assembly stays as it was meanwhile (Cancel keeps it),
/// and the new bodies come in once it is done, as one undo step.
#[test]
fn update_links_names_the_design_it_reads_while_the_window_draws() {
    let dir = scratch("links");
    let part = dir.join("plate.solidcraft");
    let case = dir.join("case.solidcraft");
    // A plate with two holes (three features: the read can be held at the third), saved without
    // its model so reading it rebuilds the features.
    let save_part = |height: f64| {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": height})).unwrap();
        for x in [10, 30] {
            s.execute("solid.cylinder", &json!({"radius": 2, "height": 200, "base": [x, 10, -1], "operation": "cut"})).unwrap();
        }
        s.execute("file.save", &json!({"path": part, "cache": false})).unwrap();
        s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
    };
    let volume = |app: &mut SolveApp| app.session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    // The holes come through the link's exchange as surfaces of their own: a close match.
    let near = |app: &mut SolveApp, v: f64| {
        let got = volume(app);
        assert!((got - v).abs() < 1e-3 * v, "{got} mm³, not {v}");
    };
    let thin = save_part(5.0);
    let mut h = crate::scenario::Harness::new();
    // The card over the design, with its Cancel: the design waits (Preferences > Wait for files).
    h.app.preferences.file_operations_wait = true;
    h.app.home.open = false;
    h.app.run("component.insert_design", json!({"path": part})).unwrap();
    h.app.run("file.save", json!({"path": case})).unwrap();
    near(&mut h.app, thin);
    let thick = save_part(12.0);
    let until = |h: &mut crate::scenario::Harness, done: &dyn Fn(&SolveApp) -> bool| {
        let began = std::time::Instant::now();
        while !done(&h.app) {
            assert!(began.elapsed() < std::time::Duration::from_secs(120), "Update Links went on");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(3);
    };

    // Held before the part's third feature: the window draws, saying what it reads.
    let assembly = h.app.session.doc.clone();
    h.app.file_load.hold_at = Some(2);
    h.app.start("component.update_links");
    assert!(h.app.file_load.busy(), "Update Links runs off the window thread");
    until(&mut h, &|app| app.file_load.features().is_some_and(|(done, total)| done >= 2 && total == 3));
    assert!(h.app.file_load.busy(), "Update Links is still reading the part");
    assert!(h.widget("Updating links").is_some(), "the overlay says Update Links is running");
    assert!(h.widget("plate (1 of 1)…").is_some(), "and names the linked design being read");
    assert!(h.widget("Rebuilding feature 3 of 3").is_some(), "with the part's rebuild progress");
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &assembly), "the assembly waits");
    // Cancel keeps the assembly as it was.
    h.app.file_load.cancel();
    until(&mut h, &|app| app.file_load.idle());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &assembly), "a cancelled update changes nothing");
    near(&mut h.app, thin);

    // Run through, it brings the edited part in, and says it is done.
    h.app.start("component.update_links");
    until(&mut h, &|app| app.file_load.idle());
    assert!(h.widget("Updating links").is_none(), "the overlay goes once it is done");
    near(&mut h.app, thick);
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Update Links done"));
    h.app.run("edit.undo", json!({})).unwrap();
    // One undo step takes it back.
    near(&mut h.app, thin);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Insert Design reads the saved design beside the window, as Insert STEP does (#11593, #12108):
/// the overlay names the file and the rebuild's progress, the design waits meanwhile, Cancel
/// keeps it as it was, and the component comes in once it is read, as one undo step.
#[test]
fn insert_design_reads_the_saved_design_while_the_window_draws() {
    let mut h = crate::scenario::Harness::new();
    // The card over the design, with its Cancel: the design waits (Preferences > Wait for files).
    h.app.preferences.file_operations_wait = true;
    h.app.home.open = false;
    // A plate with two holes (three features: the read can be held at the third), saved without
    // its model so inserting it rebuilds the features.
    let part = h.dir.join("plate.solidcraft");
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 5})).unwrap();
    for x in [10, 30] {
        s.execute("solid.cylinder", &json!({"radius": 2, "height": 200, "base": [x, 10, -1], "operation": "cut"})).unwrap();
    }
    s.execute("file.save", &json!({"path": part, "cache": false})).unwrap();
    let plate = s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    // The design it goes into already has a body of its own.
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0]})).unwrap();
    let volume = |app: &mut SolveApp| app.session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let near = |app: &mut SolveApp, v: f64| {
        let got = volume(app);
        assert!((got - v).abs() < 1e-3 * v, "{got} mm³, not {v}");
    };
    let links = |app: &mut SolveApp| app.session.execute("component.links", &json!({})).unwrap()["links"].as_array().map_or(0, Vec::len);
    let until = |h: &mut crate::scenario::Harness, done: &dyn Fn(&SolveApp) -> bool| {
        let began = std::time::Instant::now();
        while !done(&h.app) {
            assert!(began.elapsed() < std::time::Duration::from_secs(120), "Insert Design went on");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(3);
    };
    // Insert Design, and the plate picked in its file dialog.
    let insert = |h: &mut crate::scenario::Harness| {
        h.step(&json!({"choose_file": "plate.solidcraft"})).unwrap();
        h.app.start("component.insert_design");
        h.frames(2);
        // OK in its options panel inserts it, clicked frame by frame as the overlay's Cancel is
        // below. A control call's click settles, and settling waits up to 120 s for a file load
        // to end: the held load ends only on Cancel, so that click took 120 s (#25666).
        let at = crate::scenario::handle_at("dialog:ok").expect("the options panel's OK");
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [Event::PointerMoved(at), button(true), button(false)] {
            h.frame_with(vec![event]);
        }
        h.frames(2);
    };

    // Held before the plate's third feature: the window draws, saying what it reads.
    let design = h.app.session.doc.clone();
    h.app.file_load.hold_at = Some(2);
    insert(&mut h);
    assert!(h.app.file_load.busy(), "Insert Design reads the design off the window thread");
    until(&mut h, &|app| app.file_load.features().is_some_and(|(done, total)| done >= 2 && total == 3));
    assert!(h.app.file_load.busy(), "Insert Design is still reading the plate");
    assert!(h.widget(solidcraft_ui_text::tr_by_id("file_load.inserting")).is_some(), "the overlay says a file is going in");
    assert!(h.widget("plate.solidcraft…").is_some(), "and names the design being read");
    assert_eq!(h.app.file_load.features(), Some((2, 3)), "and the plate's rebuild progress, held before its third feature");
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &design), "the design waits");
    // Cancel on the overlay keeps the design as it was.
    let [x, y] = h.widget(solidcraft_ui_text::tr_by_id("ui.cancel")).expect("the overlay's Cancel");
    let at = pos2(x as f32, y as f32);
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    for event in [Event::PointerMoved(at), button(true), button(false)] {
        h.frame_with(vec![event]);
    }
    assert!(!h.app.file_load.busy(), "Cancel gives the window back at once");
    until(&mut h, &|app| app.file_load.idle());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &design), "a cancelled insert changes nothing");
    assert_eq!(links(&mut h.app), 0);
    near(&mut h.app, 1000.0);

    // Run through, it brings the plate in as a linked component and says so.
    insert(&mut h);
    until(&mut h, &|app| app.file_load.idle());
    assert!(h.widget(solidcraft_ui_text::tr_by_id("file_load.inserting")).is_none(), "the overlay goes once it is done");
    assert_eq!(links(&mut h.app), 1, "the plate is a linked component");
    near(&mut h.app, 1000.0 + plate);
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Inserted plate"));
    // One undo step takes it back.
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(links(&mut h.app), 0);
    near(&mut h.app, 1000.0);
}

/// Reload from file reads beside the window, as an insert does: the design waits, Cancel changes
/// nothing, and a file that is gone is said in the status line.
#[test]
fn reloading_a_point_cloud_runs_off_the_window_thread() {
    let dir = scratch("reload-cloud");
    let path = dir.join("scan.xyz");
    std::fs::write(&path, "0 0 0\n1 0 0\n").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.file_operations_wait = true;
    let id = ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path})).unwrap()["cloud"]).unwrap();
    h.app.tree.cloud_panel = Some(crate::browser::CloudPanel::new(&h.app, id));
    h.frames(4);
    std::fs::write(&path, "0 0 0\n1 0 0\n2 0 0\n").unwrap();
    let points = |app: &SolveApp| app.session.doc.point_clouds[0].len();
    let until_idle = |h: &mut crate::scenario::Harness| {
        let began = std::time::Instant::now();
        while !h.app.file_load.idle() {
            assert!(began.elapsed() < std::time::Duration::from_secs(120), "the reload went on");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(3);
    };
    let hold = |h: &mut crate::scenario::Harness| {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        h.app.file_load.worker_gate = Some((started_tx, release_rx));
        (started_rx, release_tx)
    };

    // The card's button: held on its worker, the window draws and the design waits.
    let design = h.app.session.doc.clone();
    let (started, release) = hold(&mut h);
    // Frame by frame: a scenario step would wait for the file operation it starts.
    let [x, y] = h.widget(solidcraft_ui_text::tr_by_id("ui.point_cloud_reload")).expect("the card offers a reload");
    let at = pos2(x as f32, y as f32);
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    for event in [Event::PointerMoved(at), button(true), button(false)] {
        h.frame_with(vec![event]);
    }
    let worker = started.recv_timeout(std::time::Duration::from_secs(60)).expect("the worker started");
    assert_ne!(worker, std::thread::current().id());
    h.frames(3);
    assert!(h.widget("Reloading point cloud").is_some(), "the overlay says what runs");
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &design), "the design waits");
    // Cancel keeps it as it was.
    h.app.file_load.cancel();
    drop(release);
    until_idle(&mut h);
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &design), "a cancelled reload changes nothing");

    // Run through, it brings the new points in, and says it is done, in one undo step.
    let r = crate::file_load::begin_request(&mut h.app, {
        let mut request = crate::file_load::Request::new("", crate::file_load::Kind::ReloadCloud);
        request.options.insert("cloud".into(), json!(id));
        request
    });
    assert!(r.is_ok() && h.app.file_load.busy());
    until_idle(&mut h);
    assert_eq!(points(&h.app), 3);
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Reload Point Cloud done"));
    // The open card folds its edits from here on, so an edit does not take the reload with it.
    assert!(h.app.tree.cloud_panel.as_ref().is_some_and(|p| p.start.first_step(&h.app.session.undo).is_none()));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(points(&h.app), 2);

    // A file that is gone: said, and the design is as it was.
    std::fs::remove_file(&path).unwrap();
    let design = h.app.session.doc.clone();
    let mut request = crate::file_load::Request::new("", crate::file_load::Kind::ReloadCloud);
    request.options.insert("cloud".into(), json!(id));
    crate::file_load::begin_request(&mut h.app, request).unwrap();
    until_idle(&mut h);
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &design));
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert!(status.contains("scan.xyz"), "{status}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A request's own `param_check` (#9184) holds on a command the file loader runs, which never
/// reaches `control::handle`: a word that is no level is refused, `strict` refuses a broken call
/// before the file is read, `warn` reads it and says what it found, and every reply says the level.
/// Any spelling the engine takes goes to the file loader too.
#[test]
fn a_file_load_is_checked_at_the_requests_own_level() {
    let dir = scratch("reload-check");
    let path = dir.join("scan.xyz");
    std::fs::write(&path, "0 0 0\n1 0 0\n").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let id = ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path})).unwrap()["cloud"]).unwrap();
    std::fs::write(&path, "0 0 0\n1 0 0\n2 0 0\n").unwrap();
    let points = |app: &SolveApp| app.session.doc.point_clouds[0].len();
    let misspelt = |level: &str| json!({"command": "pointcloud.reload", "params": {"cloud": id, "clowd": 1}, "param_check": level});

    let (v, _) = h.call_queued("engine.execute", misspelt("loud"));
    assert!(v["ok"] == false && v["error"].as_str().is_some_and(|e| e.contains("`param_check` must be off, warn or strict")), "{v}");
    let (v, _) = h.call_queued("engine.execute", misspelt("strict"));
    assert_eq!((&v["ok"], &v["param_check"]), (&json!(false), &json!("strict")), "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("clowd")), "{v}");
    assert_eq!(points(&h.app), 2, "refused unread");

    let (v, _) = h.call_queued("engine.execute", misspelt("warn"));
    assert_eq!((&v["ok"], &v["param_check"]), (&json!(true), &json!("warn")), "{v}");
    assert!(v["result"]["param_warnings"][0].as_str().is_some_and(|w| w.contains("clowd")), "{v}");
    assert_eq!(points(&h.app), 3);

    // Asked nothing, told nothing; the worker's thread shows the file loader took this spelling.
    std::fs::write(&path, "0 0 0\n1 0 0\n2 0 0\n3 0 0\n").unwrap();
    let (started_tx, started) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    release.send(()).unwrap();
    h.app.file_load.worker_gate = Some((started_tx, release_rx));
    let (v, _) = h.call_queued("engine.execute", json!({"command": "POINTCLOUD.RELOAD", "params": {"cloud": id}}));
    assert_eq!((&v["ok"], v.get("param_check")), (&json!(true), None), "{v}");
    assert_ne!(started.try_recv().expect("the file loader ran it"), std::thread::current().id());
    assert_eq!(points(&h.app), 4);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The row's Update Links asks only about its own component's server, and after Allow once
/// starts a worker scoped to that component.
#[cfg(unix)]
#[test]
fn scoped_update_links_asks_only_for_its_components_host() {
    use crate::network_prompt::{Answer, NetworkPrompt, Then, answer};
    let mut h = crate::scenario::Harness::new();
    let mut ids = Vec::new();
    for host in ["selected.example", "other.example"] {
        let id = h.app.run("component.create", json!({"name": host})).unwrap()["component"].as_u64().unwrap();
        h.app
            .session
            .doc_mut()
            .links
            .insert(id, solidcraft_engine::doc::DesignLink { path: format!(r"\\{host}\share\part.solidcraft"), ..Default::default() });
        ids.push(id);
    }
    crate::network_prompt::update_links_for(&mut h.app, Some(vec![ids[0]]));
    assert_eq!(
        h.app.network_prompt,
        Some(NetworkPrompt {
            hosts: vec!["selected.example".into()],
            then: Then::UpdateLinks(Some(vec![ids[0]])),
            design: h.app.session.uid,
            scope: None
        })
    );
    assert!(h.app.file_load.idle());
    answer(&mut h.app, Answer::Once);
    let request = h.app.file_load.current_request().expect("scoped worker after consent");
    assert_eq!(request.kind, crate::file_load::Kind::UpdateLinks);
    assert_eq!(request.options.get("components"), Some(&json!([ids[0]])));
    assert_eq!(request.allow_hosts, vec!["selected.example"]);
    h.app.file_load.cancel();
}

/// A network question asked for one design does nothing once another design has taken its place
/// without a tab switch: closing the last design leaves a new blank one, and Allow once then runs
/// nothing; the question is also dropped from the window.
#[test]
fn a_pending_network_question_does_nothing_after_its_design_is_replaced() {
    use crate::network_prompt::{Answer, NetworkPrompt, Then, answer};
    let mut h = crate::scenario::Harness::new();
    let asked_for = h.app.session.uid;
    h.app.network_prompt =
        Some(NetworkPrompt { hosts: vec!["selected.example".into()], then: Then::UpdateLinks(Some(vec![1])), design: asked_for, scope: None });
    let active = h.app.docs.active;
    crate::documents::close(&mut h.app, active, true);
    h.settle();
    assert_ne!(h.app.session.uid, asked_for, "closing the last design leaves a new one");
    answer(&mut h.app, Answer::Once);
    assert!(h.app.file_load.idle(), "nothing runs for the replaced design");
    assert_eq!(h.app.network_prompt, None);
    h.app.network_prompt =
        Some(NetworkPrompt { hosts: vec!["selected.example".into()], then: Then::UpdateLinks(None), design: asked_for, scope: None });
    h.frames(2);
    assert_eq!(h.app.network_prompt, None, "the window drops a question for another design");
}

/// A design may link to a file on another computer (`\\host\share\…`); on Windows reading it, or
/// only asking whether it is there, connects to that computer and may send it the user's sign-in.
/// Update Links and Open Linked Design ask first, naming the server: Cancel reads nothing, Allow
/// once reads it for that action alone, Always allow this server keeps it in the preferences.
/// (Unix: the crafted link names a file beside the design, so nothing leaves this computer.)
#[cfg(unix)]
#[test]
fn update_links_and_open_linked_design_ask_before_a_network_location() {
    use crate::network_prompt::{Answer, NetworkPrompt, Then, answer};
    let dir = scratch("network");
    let part = dir.join("plate.solidcraft");
    let case = dir.join("case.solidcraft");
    let crafted = r"\\evil.example\share\plate.solidcraft";
    let save_part = |height: f64| {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": height})).unwrap();
        s.execute("file.save", &json!({"path": part})).unwrap();
        // The same file under the crafted name, beside the design (a plain file name on Unix).
        std::fs::copy(&part, format!("{}/{crafted}", dir.display())).unwrap();
    };
    let volume = |app: &mut SolveApp| app.session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    save_part(5.0);
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let comp = h.app.run("component.insert_design", json!({"path": part})).unwrap()["component"].as_u64().unwrap();
    h.app.run("file.save", json!({"path": case})).unwrap();
    let feature = h.app.session.doc.links[&comp].feature;
    h.app.session.doc_mut().links.insert(comp, solidcraft_engine::doc::DesignLink { path: crafted.into(), feature, ..Default::default() });
    save_part(8.0);
    let until_idle = |h: &mut crate::scenario::Harness| {
        let began = std::time::Instant::now();
        while !h.app.file_load.idle() {
            assert!(began.elapsed() < std::time::Duration::from_secs(120), "Update Links went on");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(3);
    };

    // Update Links asks, naming the server, and Cancel reads nothing.
    let assembly = h.app.session.doc.clone();
    h.app.start("component.update_links");
    let asked = Some(NetworkPrompt { hosts: vec!["evil.example".into()], then: Then::UpdateLinks(None), design: h.app.session.uid, scope: None });
    assert_eq!(h.app.network_prompt, asked);
    assert!(h.app.file_load.idle(), "nothing is read while it asks");
    h.frames(2);
    assert!(h.widget("Always allow this server").is_some() && h.widget("Allow once").is_some(), "the question is shown");
    answer(&mut h.app, Answer::Cancel);
    h.frames(2);
    assert!(h.app.network_prompt.is_none() && h.app.file_load.idle());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &assembly), "Cancel changes nothing");
    assert!((volume(&mut h.app) - 500.0).abs() < 1e-3);

    // Allow once: the link is read for that update alone.
    h.app.start("component.update_links");
    answer(&mut h.app, Answer::Once);
    until_idle(&mut h);
    assert!((volume(&mut h.app) - 800.0).abs() < 1e-3, "{}", volume(&mut h.app));
    let links = h.app.session.execute("component.links", &json!({})).unwrap();
    assert!(links["links"][0]["found"].is_null(), "allowed once, not for good: {links}");
    assert!(h.app.preferences.network_hosts.is_empty());

    // Open Linked Design asks the same; Always allow keeps the server and opens the file.
    let link = links["links"][0].clone();
    crate::network_prompt::open_linked(&mut h.app, &link);
    assert_eq!(h.app.network_prompt.as_ref().map(|p| p.hosts.clone()), Some(vec!["evil.example".to_string()]));
    assert!(matches!(h.app.network_prompt.as_ref().map(|p| &p.then), Some(Then::OpenLinked(_))));
    assert!(h.app.file_load.idle(), "nothing is opened while it asks");
    answer(&mut h.app, Answer::Always);
    assert_eq!(h.app.preferences.network_hosts, vec!["evil.example".to_string()]);
    assert!(!h.app.file_load.idle(), "the linked design opens");
    until_idle(&mut h);
    h.app.preferences.network_hosts.clear();
    crate::prefs::apply_network(&h.app.preferences);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Open This Component's Design on a plate that a linked unit links in its turn opens the plate's
/// own file in a tab, asks first when the unit names it on another computer, and says so when it
/// is gone (#26482, #33740).
#[cfg(unix)]
#[test]
fn a_part_of_a_linked_design_opens_from_its_own_file() {
    use crate::network_prompt::{Answer, answer};
    let dir = scratch("nested-part");
    let (plate, unit, case) = (dir.join("plate.sc"), dir.join("unit.sc"), dir.join("case.sc"));
    let save_unit = |link: Option<&str>| {
        let mut s = solidcraft_engine_app::session();
        let part = s.execute("component.insert_design", &json!({"path": plate})).unwrap()["component"].as_u64().unwrap();
        s.execute("file.save", &json!({"path": unit})).unwrap();
        if let Some(link) = link {
            s.doc_mut().links.get_mut(&part).unwrap().path = link.into();
            s.execute("file.save", &json!({"path": unit})).unwrap();
        }
    };
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 5})).unwrap();
    s.execute("file.save", &json!({"path": plate})).unwrap();
    save_unit(None);
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.insert_design", json!({"path": unit, "structure": true})).unwrap();
    h.app.run("file.save", json!({"path": case})).unwrap();
    let doc = &h.app.session.doc;
    let kept = doc.components.iter().find(|c| doc.link_keeping_component(c.id).is_some()).map(|c| c.id).unwrap();
    let target = crate::context_menu::Target::Component { id: kept };
    let row = crate::context_menu::entries(&h.app, &target).into_iter().find(|i| i.id == "ui.openComponentDesign").unwrap();
    let pick = |h: &mut crate::scenario::Harness| crate::context_menu::run_item(&mut h.app, &row, egui::Pos2::ZERO);

    // On another computer: it asks, and nothing is read until it is allowed.
    save_unit(Some(r"\\evil.example\share\plate.sc"));
    pick(&mut h);
    assert_eq!(h.app.network_prompt.as_ref().map(|p| p.hosts.clone()), Some(vec!["evil.example".to_string()]));
    assert!(h.app.file_load.idle(), "nothing is opened while it asks");
    answer(&mut h.app, Answer::Cancel);
    // Gone.
    save_unit(Some("gone.sc"));
    pick(&mut h);
    assert!(h.app.file_load.idle() && h.app.status.as_ref().is_some_and(|s| s.0.contains("gone.sc")), "{:?}", h.app.status);
    // There: it opens, and the assembly keeps its tab.
    save_unit(None);
    pick(&mut h);
    let began = std::time::Instant::now();
    while !h.app.file_load.idle() {
        assert!(began.elapsed() < std::time::Duration::from_secs(120), "opening went on");
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    h.frames(3);
    assert_eq!(h.app.session.path.as_deref().map(std::path::Path::new), Some(plate.as_path()), "{:?}", h.app.status);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pending network question belongs to the design it was asked for: switching designs drops it,
/// so its component ids are never applied to another design.
#[test]
fn switching_designs_drops_a_pending_network_question() {
    use crate::network_prompt::{NetworkPrompt, Then};
    let mut h = crate::scenario::Harness::new();
    crate::documents::new_tab(&mut h.app);
    h.settle();
    assert_eq!(h.app.docs.active, 1, "a second design is open");
    h.app.network_prompt = Some(NetworkPrompt {
        hosts: vec!["selected.example".into()],
        then: Then::UpdateLinks(Some(vec![1])),
        design: h.app.session.uid,
        scope: None,
    });
    crate::documents::switch(&mut h.app, 0);
    assert_eq!(h.app.docs.active, 0);
    assert_eq!(h.app.network_prompt, None);
    assert!(h.app.file_load.idle());
}

/// Reload from file on a cloud whose file a design names on another computer asks first, naming
/// the server; Cancel reads nothing, and a local file does not ask.
#[test]
fn reloading_a_point_cloud_on_a_network_location_asks_first() {
    use crate::network_prompt::{Answer, NetworkPrompt, Then, answer, reload_cloud};
    let dir = scratch("reload-cloud-network");
    let path = dir.join("scan.xyz");
    std::fs::write(&path, "0 0 0\n1 0 0\n").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let id = ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path})).unwrap()["cloud"]).unwrap();
    let local = h.app.session.doc.point_clouds[0].source.clone();
    let until_idle = |h: &mut crate::scenario::Harness| {
        let began = std::time::Instant::now();
        while !h.app.file_load.idle() {
            assert!(began.elapsed() < std::time::Duration::from_secs(120), "the reload went on");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(3);
    };

    let crafted = r"\\evil.example\share\scan.xyz";
    h.app.session.doc_mut().point_clouds[0].source = crafted.into();
    let design = h.app.session.doc.clone();
    reload_cloud(&mut h.app, id, crafted);
    assert_eq!(
        h.app.network_prompt,
        Some(NetworkPrompt { hosts: vec!["evil.example".into()], then: Then::ReloadCloud(id), design: h.app.session.uid, scope: None })
    );
    assert!(h.app.file_load.idle(), "nothing is read while it asks");
    answer(&mut h.app, Answer::Cancel);
    h.frames(2);
    assert!(h.app.network_prompt.is_none() && h.app.file_load.idle());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &design), "Cancel changes nothing");

    // Allow once holds for that reload alone, and the preferences keep nothing.
    reload_cloud(&mut h.app, id, crafted);
    answer(&mut h.app, Answer::Once);
    assert!(!h.app.file_load.idle(), "the file operation runs");
    until_idle(&mut h);
    assert!(h.app.preferences.network_hosts.is_empty());
    let refused = h.app.session.execute("pointcloud.reload", &json!({"cloud": id})).unwrap_err().to_string();
    assert!(refused.contains("evil.example") && refused.contains("Reload from file"), "{refused}");

    // A local file does not ask.
    h.app.session.doc_mut().point_clouds[0].source = local.clone();
    std::fs::write(&path, "0 0 0\n1 0 0\n2 0 0\n").unwrap();
    reload_cloud(&mut h.app, id, &local);
    assert!(h.app.network_prompt.is_none());
    until_idle(&mut h);
    assert_eq!(h.app.session.doc.point_clouds[0].len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `doc.open` with `new_tab` over the control channel lands in a tab of its own, even where the
/// shown design is blank (an ordinary open replaces that one), and one that fails opens no tab.
#[test]
fn a_control_open_with_new_tab_lands_in_a_tab_of_its_own() {
    let dir = scratch("control-new-tab");
    let paths: Vec<String> = [("a", 5), ("b", 6)]
        .into_iter()
        .map(|(name, side)| {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &json!({"length": side, "width": side, "height": side})).unwrap();
            let path = dir.join(format!("{name}.solidcraft")).to_string_lossy().into_owned();
            s.execute("file.save", &json!({"path": path})).unwrap();
            path
        })
        .collect();
    let mut w = Win::new();
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let open = |w: &mut Win, params: serde_json::Value| {
        let (req, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": params}));
        tx.send(req).unwrap();
        for _ in 0..100_000 {
            w.frame(vec![]);
            if let Ok(reply) = reply.try_recv() {
                return reply;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("no reply");
    };

    let blank = w.app.session.document_id.clone();
    let reply = open(&mut w, json!({"path": paths[0], "new_tab": true}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!((w.app.docs.count(), w.app.docs.active), (2, 1), "the blank design keeps its tab");
    assert_eq!(w.app.session.path.as_deref(), Some(paths[0].as_str()));
    let reply = open(&mut w, json!({"path": paths[1], "new_tab": true}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!((w.app.docs.count(), w.app.docs.active), (3, 2));
    assert_eq!(w.app.session.path.as_deref(), Some(paths[1].as_str()));
    let shown: Vec<_> = crate::documents::open_sessions(&w.app).iter().map(|s| (s.document_id.clone(), s.path.clone())).collect();
    assert_eq!(shown[0], (blank, None), "the design that was open is as it was");
    assert_eq!(shown[1].1.as_deref(), Some(paths[0].as_str()));

    let missing = dir.join("missing.solidcraft").to_string_lossy().into_owned();
    let reply = open(&mut w, json!({"path": missing, "new_tab": true}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!((w.app.docs.count(), w.app.docs.active), (3, 2), "a failed open opens no tab");

    // Without it a blank design is replaced, as before.
    let mut w = Win::new();
    let (tx2, rx2) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx2);
    let (req, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": paths[0]}}));
    tx2.send(req).unwrap();
    while reply.try_recv().is_err() {
        w.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(w.app.docs.count(), 1, "the blank design was replaced");
    let _ = std::fs::remove_dir_all(dir);
}

/// Picks two designs in one File > Open dialog, from the start tab `w` has, and waits until
/// `open` designs with a file are open: the picked paths, and the open ones in tab order.
fn pick_two_designs(w: &mut Win, dir: &std::path::Path, open: usize) -> (Vec<String>, Vec<String>) {
    let paths: Vec<String> = [("a", 5), ("b", 6)]
        .into_iter()
        .map(|(name, side)| {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &json!({"length": side, "width": side, "height": side})).unwrap();
            let path = dir.join(format!("{name}.solidcraft")).to_string_lossy().into_owned();
            s.execute("file.save", &json!({"path": path})).unwrap();
            path
        })
        .collect();
    let picked = paths.clone();
    w.app.services.pick_open_many = Some(Box::new(move |_| Box::pin(std::future::ready(picked.clone()))));
    w.app.pick_open_file();
    let open_paths = |w: &Win| crate::documents::open_sessions(&w.app).iter().filter_map(|s| s.path.clone()).collect::<Vec<_>>();
    for _ in 0..100_000 {
        w.frame(vec![]);
        if open_paths(w).len() == open {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let opened = open_paths(w);
    (paths, opened)
}

/// File > Open with two designs picked in one dialog opens both: the first takes the empty start
/// tab, as a single pick does, and the second opens in a tab of its own (as dropped files do).
#[test]
fn file_open_with_two_designs_picked_opens_each_in_its_own_tab() {
    let dir = scratch("open-two-picked");
    let mut w = Win::new();
    let (paths, opened) = pick_two_designs(&mut w, &dir, 2);
    assert_eq!(opened, paths, "both picked designs are open, in the order picked");
    assert_eq!(w.app.docs.count(), 2, "the first took the empty start tab, the second a tab of its own");
    let _ = std::fs::remove_dir_all(dir);
}

/// The same from a design with work in it: it keeps its tab, and the picked designs follow it in
/// the order picked.
#[test]
fn file_open_with_two_designs_picked_keeps_their_order_after_the_shown_design() {
    let dir = scratch("open-two-picked-after");
    let mut w = Win::new();
    w.app.session.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4})).unwrap();
    let shown = dir.join("shown.solidcraft").to_string_lossy().into_owned();
    w.app.session.execute("file.save", &json!({"path": shown})).unwrap();
    let (paths, opened) = pick_two_designs(&mut w, &dir, 3);
    assert_eq!(opened, [vec![shown], paths].concat(), "the shown design, then those picked, in order");
    assert_eq!(w.app.docs.count(), 3);
    let _ = std::fs::remove_dir_all(dir);
}

/// A file dropped on Home answers File > Open itself where the host's dialog takes several files, as
/// the desktop's does: no dialog shows, and an SVG gets its placement window (#34522).
#[test]
fn a_dropped_file_never_shows_the_dialog_for_several_files() {
    use crate::dialogs::Kind;
    use crate::scenario::Harness;

    let window = || {
        let mut h = Harness::new();
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let (one, many) = (asked.clone(), asked.clone());
        h.app.services.pick_open = Some(Box::new(move |_| {
            one.set(one.get() + 1);
            Box::pin(std::future::ready(None))
        }));
        h.app.services.pick_open_many = Some(Box::new(move |_| {
            many.set(many.get() + 1);
            Box::pin(std::future::ready(Vec::new()))
        }));
        (h, asked)
    };
    for home in [true, false] {
        let (mut h, asked) = window();
        let path = h.dir.join("plate.svg").to_string_lossy().into_owned();
        std::fs::write(
            &path,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect width="20" height="10"/></svg>"#,
        )
        .unwrap();
        h.app.home.open = home;
        h.app.drop_path(&path);
        assert_eq!(asked.get(), 0, "Home {home}: no Open dialog");
        h.step(&json!({"until": {"dialog": "InsertDrawing"}})).unwrap();
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the SVG placement window is open") };
        assert_eq!(p.path, path);
        assert!(h.app.dropped_pick.is_none(), "the drop was taken");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        h.app.start("doc.open");
        assert_eq!(asked.get(), 1, "a later File > Open asks for its files");
    }
    // The other kinds of file go in without File > Open: no dialog for them either.
    for name in ["part.solidcraft", "part.step", "part.stl", "plate.dxf", "scan.xyz", "photo.png", "board.kicad_pcb"] {
        for home in [true, false] {
            let (mut h, asked) = window();
            let path = h.dir.join(name).to_string_lossy().into_owned();
            std::fs::write(&path, "0 0 0\n").unwrap();
            h.app.home.open = home;
            h.app.drop_path(&path);
            h.frames(2);
            assert_eq!(asked.get(), 0, "{name}, Home {home}: no Open dialog");
            assert!(h.app.dropped_pick.is_none(), "{name}, Home {home}");
        }
    }
}

/// A control-channel (MCP) open is answered when the file is in, with the synchronous
/// command's reply, and the window draws frames while it waits. Commands sent meanwhile wait.
#[test]
fn a_control_open_answers_after_loading_without_freezing_the_window() {
    let dir = scratch("control");
    let path = large_design(&dir, 4);
    let mut sync = solidcraft_engine_app::session();
    let expected = sync.execute("doc.open", &json!({"path": path})).unwrap();
    let mut w = Win::new();
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (open, open_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": path}}));
    let (count, count_rx) = crate::control::ControlRequest::new("document.inspect", json!({}));
    let (edit, edit_rx) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}));
    for r in [open, count, edit] {
        tx.send(r).unwrap();
    }
    let mut frames = 0;
    let reply = loop {
        frames += 1;
        w.frame(vec![]);
        if let Ok(v) = open_rx.try_recv() {
            break v;
        }
        assert!(frames < 100_000);
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["result"], expected);
    assert!(count_rx.try_recv().is_ok(), "inspection answered while the file loaded");
    // Its bodies are meshed after it opened, and its Home picture drawn then, off the UI thread.
    while crate::open_meshing::active(&w.app) {
        w.frame(vec![]);
    }
    assert!(crate::home::remembering(&w.app.home), "the Home picture is drawn off the UI thread");
    for _ in 0..3 {
        w.frame(vec![]);
    }
    let edited = edit_rx.try_recv().expect("the held edit ran after the open");
    assert_eq!(edited["ok"], true, "{edited}");
    assert_eq!(w.app.session.doc.features.len(), sync.doc.features.len() + 1, "the edit went into the opened design");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A control-channel (MCP) import hands its `up` and `names` to the command, as the engine
/// session takes them, and a caller that said which way is up is not offered to stand the part up.
#[test]
fn a_control_import_passes_up_and_names_on() {
    let dir = scratch("import-options");
    let path = dir.join("tall_in_y.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    // Another program's file: SolidCraft's own exports are not offered (#5150).
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'")).unwrap();

    // The reply, the part's height and whether the offer is up, for an import by this window.
    let import = |params: serde_json::Value| {
        let mut w = Win::new();
        // This test is about the caller's `up`, not the note's lying-on-its-back guess (#7717): every
        // file from another program gets the offer, as before.
        w.app.preferences.stand_up_unknown = crate::prefs::StandUpUnknown::Ask;
        let (tx, rx) = std::sync::mpsc::channel();
        w.app.control_rx = Some(rx);
        let (req, reply_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "file.insert_step", "params": params.clone()}));
        tx.send(req).unwrap();
        let mut reply = None;
        for _ in 0..100_000 {
            w.frame(vec![]);
            reply = reply_rx.try_recv().ok();
            if reply.is_some() {
                break;
            }
        }
        let reply = reply.expect("the import was answered");
        assert_eq!(reply["ok"], true, "{params}: {reply}");
        let mut sync = solidcraft_engine_app::session();
        assert_eq!(reply["result"], sync.execute("file.insert_step", &params).unwrap(), "the window's reply is the session's");
        let b = solidcraft_engine::view::bounds(&w.app.session).unwrap();
        (reply, [b.max.x - b.min.x, b.max.y - b.min.y, b.max.z - b.min.z], w.app.stand_up.is_some())
    };

    // As before: the file's axes, and the offer to stand it up.
    let (_, size, offered) = import(json!({"path": path}));
    assert!(size[1] > 39.9 && offered, "{size:?} {offered}");
    // Y up said by the caller: stood up by the import, nothing left to offer.
    let (reply, size, offered) = import(json!({"path": path, "up": "y", "names": "product"}));
    assert!(size[2] > 39.9 && !offered, "{size:?} {offered}: {reply}");
    assert!(reply["result"]["stand_up"].is_u64(), "{reply}");
    // Z up said by the caller: kept as it is, and not asked about either.
    let (_, size, offered) = import(json!({"path": path, "up": "z"}));
    assert!(size[1] > 39.9 && !offered, "{size:?} {offered}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The normal off-thread opening path uses the original file digest and the same remembered
/// answer as synchronous opening, without adding a second offer.
#[test]
fn stand_up_memory_applies_after_an_off_thread_open() {
    let dir = scratch("stand-up-memory");
    let path = dir.join("plate.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap().replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'");
    std::fs::write(&path, text).unwrap();
    let mut w = Win::new();
    w.app.preferences.stand_up_unknown = crate::prefs::StandUpUnknown::Ask;
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let open = |w: &mut Win| {
        let (req, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command":"doc.open", "params":{"path":path}}));
        tx.send(req).unwrap();
        for _ in 0..100_000 {
            w.frame(vec![]);
            if let Ok(reply) = reply.try_recv() {
                assert_eq!(reply["ok"], true, "{reply}");
                assert!(reply["result"]["content_sha256"].is_string());
                return;
            }
        }
        panic!("the import was not answered");
    };
    open(&mut w);
    assert!(w.app.stand_up.is_some());
    crate::prefs::control(&mut w.app, &json!({"stand_up":true})).unwrap();
    let stood = solidcraft_engine::view::bounds(&w.app.session).unwrap();
    open(&mut w);
    assert!(w.app.stand_up.is_none());
    assert_eq!(solidcraft_engine::view::bounds(&w.app.session).unwrap(), stood);
    std::fs::remove_dir_all(dir).unwrap();
}

/// #4676: a control-channel import's `matrix` and `name` reach the command, as they do when it
/// runs in a session: the part lands where the matrix puts it, under the name given.
#[test]
fn a_control_import_passes_its_matrix_and_name_on() {
    let dir = scratch("import-matrix");
    let path = dir.join("plate.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 60, "width": 40, "height": 5})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    let params = json!({"path": path, "matrix": [1, 0, 0, 100, 0, 1, 0, 0, 0, 0, 1, 0], "name": "Bracket"});
    let mut w = Win::new();
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (req, reply_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "file.insert_step", "params": params.clone()}));
    tx.send(req).unwrap();
    let mut reply = None;
    for _ in 0..100_000 {
        w.frame(vec![]);
        reply = reply_rx.try_recv().ok();
        if reply.is_some() {
            break;
        }
    }
    let reply = reply.expect("the import was answered");
    assert_eq!(reply["ok"], true, "{reply}");
    let mut sync = solidcraft_engine_app::session();
    assert_eq!(reply["result"], sync.execute("file.insert_step", &params).unwrap(), "the window's reply is the session's");
    let b = solidcraft_engine::view::bounds(&w.app.session).unwrap();
    assert!((b.min.x - 100.0).abs() < 1e-6 && (b.max.x - 160.0).abs() < 1e-6, "moved by the matrix: {b:?}");
    assert!(w.app.session.doc.components.iter().any(|c| c.name == "Bracket"), "named as asked");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #10198: the web build cannot start the meshing thread. An opened design is still drawn whole
/// and its "Loading parts" note goes, instead of an empty view with "Loading parts n/n" for good.
#[test]
fn an_opened_design_is_drawn_whole_when_meshing_has_no_thread() {
    let dir = scratch("progressive-no-thread");
    let path = large_design(&dir, 6);
    let mut w = Win::new();
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (open, open_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": path}}));
    tx.send(open).unwrap();
    crate::open_meshing::without_threads(|| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while open_rx.try_recv().is_err() {
            w.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(1));
            assert!(std::time::Instant::now() < deadline, "the open answers");
        }
        for _ in 0..100 {
            if !crate::open_meshing::active(&w.app) {
                break;
            }
            w.frame(vec![]);
        }
    });
    assert!(!crate::open_meshing::active(&w.app), "the parts are in: {:?}", crate::open_meshing::progress(&w.app));
    let world = w.app.session.world_state().unwrap();
    assert!(!world.bodies.is_empty());
    assert_eq!(crate::open_meshing::shown_world(&w.app).bodies.len(), world.bodies.len(), "the whole design is drawn");
}

/// An opened design is in the window before its bodies are meshed: the view draws the bodies
/// meshed so far (never meshing one itself), framed from their outlines, until all are.
#[test]
fn an_opened_design_shows_its_bodies_as_they_are_meshed() {
    let dir = scratch("progressive");
    let path = large_design(&dir, 24);
    let mut w = Win::new();
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (open, open_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": path}}));
    tx.send(open).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while open_rx.try_recv().is_err() {
        w.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(std::time::Instant::now() < deadline, "the open answers");
    }
    let mut seen = Vec::new();
    while crate::open_meshing::active(&w.app) {
        let shown = crate::open_meshing::shown_world(&w.app);
        assert!(shown.bodies.iter().all(|b| b.cached_mesh().is_some()), "only meshed bodies are drawn");
        let (done, total) = crate::open_meshing::progress(&w.app).unwrap();
        assert!(done <= total && total == w.app.session.world_state().unwrap().bodies.len(), "Loading parts {done}/{total}");
        seen.push(shown.bodies.len());
        w.frame(vec![]);
    }
    assert!(seen.windows(2).all(|p| p[0] <= p[1]), "the picture only grows: {seen:?}");
    let world = w.app.session.world_state().unwrap();
    // Then the whole design (in the order its bodies came, kept until the design changes).
    let names = |st: &solidcraft_engine::doc::ModelState| {
        let mut n: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
        n.sort();
        n
    };
    assert_eq!(names(&crate::open_meshing::shown_world(&w.app)), names(&world), "then the whole design");
    assert!(world.bodies.iter().all(|b| b.cached_mesh().is_some()));
    // Framed from the meshes now, as a synchronous open frames it.
    let framed = w.app.cam;
    w.app.fit_view();
    // Floating viewport framing can round the same bounds by a few ulps.
    let refitted = w.app.cam;
    assert!((refitted.target - framed.target).len() < 1e-9);
    assert!((refitted.distance - framed.distance).abs() < 1e-9);
    assert_eq!(
        (refitted.yaw, refitted.pitch, refitted.roll, refitted.fov, refitted.up),
        (framed.yaw, framed.pitch, framed.roll, framed.fov, framed.up)
    );
    // An edit after that: the viewport draws the session's world again.
    w.app.session.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
    w.frame(vec![]);
    assert!(std::sync::Arc::ptr_eq(&crate::open_meshing::shown_world(&w.app), &w.app.session.world_state().unwrap()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A screenshot asked for right after an open shows the whole design: it waits for the meshing,
/// and what was asked after it waits for it.
#[test]
fn a_screenshot_after_an_open_waits_for_the_whole_design() {
    let dir = scratch("progressive-shot");
    let path = large_design(&dir, 24);
    let mut w = Win::new();
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (open, open_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": path}}));
    tx.send(open).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while open_rx.try_recv().is_err() {
        w.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(std::time::Instant::now() < deadline, "the open answers");
    }
    if !crate::open_meshing::active(&w.app) {
        return; // Meshed already: nothing to wait for on this machine.
    }
    let (shot, _shot_rx) = crate::control::ControlRequest::new("ui.screenshot", json!({}));
    let (count, count_rx) = crate::control::ControlRequest::new("document.inspect", json!({}));
    tx.send(shot).unwrap();
    tx.send(count).unwrap();
    w.frame(vec![]);
    if crate::open_meshing::active(&w.app) {
        assert!(count_rx.try_recv().is_err(), "a request after the screenshot waits for it");
    }
    while crate::open_meshing::active(&w.app) {
        w.frame(vec![]);
    }
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert!(count_rx.try_recv().is_ok(), "answered once the design is meshed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An assembly of a few rounded parts placed many times, as a STEP file: an import that takes a
/// while to read, place and mesh.
fn step_assembly(dir: &std::path::Path) -> String {
    let mut s = solidcraft_engine_app::session();
    // Distinct parts (each meshed on its own), each placed a few times (placed copies share it).
    for k in 0..40 {
        let len = 30.0 + k as f64;
        let part = s.execute("component.create", &json!({"name": format!("Bracket {k}")})).unwrap()["component"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length": len, "width": 20, "height": 8, "operation": "new"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 6, "height": 20, "base": [10, 10, 0], "operation": "join"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 2.5, "height": 40, "base": [len - 10.0, 10, -10], "operation": "cut"})).unwrap();
        s.execute("solid.fillet", &json!({"edges": [[len / 2.0, 0, 8]], "radius": 3})).unwrap();
        s.execute("solid.sphere", &json!({"radius": 4, "center": [10, 10, 24], "operation": "join"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        for i in 1..5 {
            s.execute("occurrence.copy", &json!({"component": part, "translate": [i as f64 * 80.0, k as f64 * 40.0, 0]})).unwrap();
        }
    }
    let path = dir.join("assembly.step").to_string_lossy().to_string();
    s.execute("file.export", &json!({"path": path})).unwrap();
    path
}

/// Open `path` through the window as a person would, every frame timed, until it is in and meshed.
/// The slowest frame: ms and the phase it was in.
fn open_timed(path: &str) -> (Win, (f64, &'static str)) {
    let mut w = Win::new();
    w.app.frame_watch.slowest = (0.0, "idle");
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (open, open_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": path}}));
    tx.send(open).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
    let mut answered = false;
    while !answered || crate::open_meshing::active(&w.app) || !w.app.file_load.idle() {
        w.frame(vec![]);
        answered |= open_rx.try_recv().is_ok();
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(std::time::Instant::now() < deadline, "{path} opens");
    }
    let slowest = w.app.frame_watch.slowest;
    eprintln!("{path}: slowest frame {:.1} ms while {}, {} bodies", slowest.0, slowest.1, w.app.session.world_state().unwrap().bodies.len());
    (w, slowest)
}

/// An assembly a person opens has its parts locked together, as before; with Preferences > Design >
/// "Open assemblies with their parts unlocked" on they are free and the design starts in Assemble
/// mode, so a drag moves one at once. An insert stays locked, and a program that opens the file gets what it asked for (#25335).
#[test]
fn a_person_opens_an_assembly_with_its_parts_unlocked_when_the_preference_says_so() {
    let dir = scratch("open-unlocked");
    let path = {
        let mut s = solidcraft_engine_app::session();
        for (name, corner) in [("Base", [0, 0, 0]), ("Cover", [0, 0, 20])] {
            s.execute("component.create", &json!({"name": name})).unwrap();
            s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 8, "corner": corner, "operation": "new"})).unwrap();
            s.execute("component.activate", &json!({"component": 0})).unwrap();
        }
        let path = dir.join("two-parts.step").to_string_lossy().to_string();
        s.execute("file.export", &json!({"path": path})).unwrap();
        path
    };
    assert!(!crate::prefs::Prefs::default().unlock_opened_assemblies, "off by default");
    for (on, insert, program, locked) in
        [(false, false, false, true), (true, false, false, false), (true, true, false, true), (true, false, true, true)]
    {
        let mut w = Win::new();
        w.app.preferences.ask_import_options = false;
        w.app.preferences.unlock_opened_assemblies = on;
        w.app.home.open = false;
        if program {
            w.app.run("doc.open", json!({"path": path})).unwrap();
        } else {
            crate::file_load::begin(&mut w.app, &path, insert);
        }
        frames_until(&mut w, "the assembly is in", |app| app.file_load.idle() && bodies(app) == 2);
        let s = &w.app.session;
        assert_eq!(s.doc.assembly.rigid_groups.len(), usize::from(locked), "preference {on}, insert {insert}, program {program}");
        let cover = s.doc.occurrences.iter().find(|o| o.name.starts_with("Cover")).unwrap().id;
        assert_eq!(s.held_by_rigid_group(cover).is_some(), locked);
        assert_eq!(s.assembling(), !locked, "a drag moves a part in Assemble mode only");
        assert_eq!(w.app.ui.tab == crate::workspace::ASSEMBLE_MODE_TAB, !locked);
    }
    // A file of a single part starts as it does without the preference.
    let single = dir.join("single.step").to_string_lossy().to_string();
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 8})).unwrap();
    s.execute("file.export", &json!({"path": single})).unwrap();
    let mut w = Win::new();
    w.app.preferences.ask_import_options = false;
    w.app.preferences.unlock_opened_assemblies = true;
    w.app.home.open = false;
    crate::file_load::begin(&mut w.app, &single, false);
    frames_until(&mut w, "the part is in", |app| app.file_load.idle() && bodies(app) == 1);
    assert!(!w.app.session.assembling(), "one part has nothing to pull aside");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window stays responsive through every phase of opening a design: a STEP assembly imported,
/// the design saved with its model and opened again, and saved without it and opened again. No
/// frame on the window thread takes longer than the budget (the test names the phase that did).
#[test]
fn opening_a_large_design_never_stalls_the_window() {
    /// The frame budget: a frame that draws the design takes a fraction of this on an idle machine,
    /// but a whole test run on a loaded one has every other binary of the suite asking for the CPU
    /// at the same time, and the window thread is descheduled with the rest of them, so the same
    /// frame then takes seconds. A window that works answers at once, so raising the budget does
    /// not make the test take longer. The freeze this test watches for lasted minutes, not
    /// seconds: a window stuck for a minute is still caught here. This is the limit #6072 gave the
    /// agent probe, which the same contention kept from starting within three seconds.
    const BUDGET_MS: f64 = 20_000.0;
    let dir = scratch("watchdog");
    let step = step_assembly(&dir);
    let (mut w, (ms, phase)) = open_timed(&step);
    assert!(ms < BUDGET_MS, "STEP import: a {ms:.0} ms frame while {phase}");
    assert!(w.app.session.world_state().unwrap().bodies.len() >= 200);
    for (name, cache) in [("cached.solidcraft", true), ("plain.solidcraft", false)] {
        let path = dir.join(name).to_string_lossy().to_string();
        w.app.session.execute("file.save_as", &json!({"path": path, "cache": cache})).unwrap();
        let (_, (ms, phase)) = open_timed(&path);
        assert!(ms < BUDGET_MS, "{name}: a {ms:.0} ms frame while {phase}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #3171: the second STEP open completes even if the cancelled worker has not returned.
#[test]
fn cancelling_a_step_open_releases_the_slot_before_the_worker_returns() {
    let dir = scratch("step-cancel-reopen");
    let path = dir.join("box.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    let mut expected = solidcraft_engine_app::session();
    expected.execute("doc.open", &json!({"path": path})).unwrap();

    // The card over the design, with its Cancel: the design waits (Preferences > Wait for files).
    let mut w = Win::new();
    w.app.preferences.file_operations_wait = true;
    let blank = w.app.session.doc.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    w.app.file_load.worker_gate = Some((started_tx, release_rx));
    let (first, first_reply) = crate::control::ControlRequest::new("engine.execute", json!({"command":"doc.open", "params":{"path":path}}));
    assert!(crate::file_load::control(&mut w.app, first).is_none());
    started_rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    for _ in 0..3 {
        w.frame(vec![]);
    }
    let cancel = crate::scenario::handle_at("file_loading:cancel").unwrap();
    w.gesture(&[cancel]);
    assert!(w.app.file_load.idle(), "Cancel releases the slot while the first worker is still held");
    let cancelled = first_reply.try_recv().expect("the cancelled caller is answered immediately");
    assert_eq!(cancelled["ok"], false);
    assert!(cancelled["error"].as_str().unwrap().contains("cancelled"));
    assert!(std::sync::Arc::ptr_eq(&blank, &w.app.session.doc));

    let (second, second_reply) = crate::control::ControlRequest::new("engine.execute", json!({"command":"doc.open", "params":{"path":path}}));
    assert!(crate::file_load::control(&mut w.app, second).is_none());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let reply = loop {
        w.frame(vec![]);
        if let Ok(reply) = second_reply.try_recv() {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "the second import completes before releasing the first");
        std::thread::yield_now();
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(fingerprint(&w.app.session), fingerprint(&expected));
    assert_eq!(w.app.docs.count(), 1);
    release_tx.send(()).unwrap();
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert_eq!(fingerprint(&w.app.session), fingerprint(&expected));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An opened design comes up at the home view, framed on its own model: the angle the design
/// before it was left at doesn't carry over, and a design opened while the Home screen is over
/// the viewport is framed when the viewport is drawn, not against the layout of what was there
/// before (which left the design wherever the camera happened to be).
#[test]
fn an_opened_design_comes_up_at_the_home_view() {
    use solidcraft_viewport::StandardView;
    let dir = scratch("home-view");
    let path = large_design(&dir, 4);
    let home_angles = {
        let mut cam = solidcraft_viewport::Camera::default();
        cam.set_view(StandardView::Iso);
        (cam.yaw, cam.pitch, cam.roll)
    };
    let mut w = Win::new();
    // The view the design before it was left at: straight down, zoomed right in.
    w.app.cam.set_view(StandardView::Top);
    w.app.cam.distance = 12.0;
    w.app.cam.target = cad_values::Vec3::new(50.0, -70.0, 3.0);
    // Opened from the Home screen, which covers the viewport while the design goes in: the
    // viewport is not drawn, so the layout a fit would be framed into is the one left over from
    // what was there before, which cannot frame anything.
    let revision = w.app.session.revision;
    w.app.home.show(revision);
    let stale = Rect::from_min_size(Pos2::ZERO, vec2(24.0, 24.0));
    w.app.open_path_async(&path);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while w.app.file_load.busy() {
        w.app.viewport.rect = Some(stale);
        w.frame(vec![]);
        assert!(std::time::Instant::now() < deadline, "the open finishes");
        std::thread::yield_now();
    }
    // The design is meshed and framed while the Home screen is still over the viewport, as it is
    // for a design opened from it: nothing draws the viewport in between, so nothing frames the
    // design again afterwards.
    while crate::open_meshing::active(&w.app) {
        w.app.viewport.rect = Some(stale);
        w.frame(vec![]);
        assert!(std::time::Instant::now() < deadline, "the meshing finishes");
        std::thread::yield_now();
    }
    for _ in 0..4 {
        w.app.viewport.rect = Some(stale);
        w.frame(vec![]);
    }
    // The Home screen closes and the viewport is drawn for the first time since the open.
    w.app.home.open = false;
    for _ in 0..4 {
        w.frame(vec![]);
    }
    assert_eq!((w.app.cam.yaw, w.app.cam.pitch, w.app.cam.roll), home_angles, "opened at the home view");
    // Framed on its model, as a fit asked for now frames it: not left at the default camera.
    let opened = w.app.cam;
    w.app.fit_view();
    let refitted = w.app.cam;
    assert!((refitted.target - opened.target).len() < 1e-6, "framed on the model: {opened:?} vs {refitted:?}");
    assert!((refitted.distance - opened.distance).abs() < 1e-6, "framed on the model: {opened:?} vs {refitted:?}");
    // A synchronous open (the control channel's) into a blank design, which keeps its tab and so
    // its camera, comes up at the home view too.
    let other = scratch("home-view-sync");
    let second = large_design(&other, 2);
    crate::documents::new_design(&mut w.app);
    w.frame(vec![]);
    w.app.cam.set_view(StandardView::Front);
    w.app.open_path(&second);
    for _ in 0..4 {
        w.frame(vec![]);
    }
    assert_eq!((w.app.cam.yaw, w.app.cam.pitch, w.app.cam.roll), home_angles, "a synchronous open too");
    let _ = std::fs::remove_dir_all(&other);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design saved with a Home view of its own (Set Current View as Home) opens at that view, as
/// its designer set it for whoever opens it next: not at the iso view, and not framed again
/// (#28968). Both the window's open and a synchronous one (the control channel's).
#[test]
fn an_opened_design_comes_up_at_its_own_home_view() {
    let dir = scratch("own-home-view");
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 10})).unwrap();
    let fov = solidcraft_viewport::Camera::default().fov;
    let camera = json!({"target": [12.0, -7.0, 4.0], "yaw": 2.2, "pitch": -0.45, "distance": 333.0, "fov": fov, "roll": 0.0});
    s.execute("view.set_home", &json!({"camera": camera})).unwrap();
    let home = solidcraft_engine::view::home_view(&s).unwrap();
    let path = dir.join("own-home.solidcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": path})).unwrap();
    // A second file for the synchronous open: the first is still open in its tab then, and an open
    // of it would only show that tab.
    let second = dir.join("own-home-2.solidcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": second})).unwrap();
    let third = dir.join("own-home-3.solidcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": third})).unwrap();
    let at_home = |cam: &solidcraft_viewport::Camera| {
        (cam.yaw - home.yaw).abs() < 1e-9
            && (cam.pitch - home.pitch).abs() < 1e-9
            && (cam.roll - home.roll).abs() < 1e-9
            && (cam.distance - home.distance).abs() < 1e-6
            && (cam.target - home.target).len() < 1e-6
    };

    let mut w = Win::new();
    w.app.cam.set_view(solidcraft_viewport::StandardView::Top);
    w.app.open_path_async(&path);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while w.app.file_load.busy() || crate::open_meshing::active(&w.app) {
        w.frame(vec![]);
        assert!(std::time::Instant::now() < deadline, "the open finishes");
        std::thread::yield_now();
    }
    for _ in 0..4 {
        w.frame(vec![]);
    }
    assert!(at_home(&w.app.cam), "opened at its Home view: {:?} vs {home:?}", w.app.cam);

    crate::documents::new_design(&mut w.app);
    w.frame(vec![]);
    w.app.cam.set_view(solidcraft_viewport::StandardView::Front);
    w.app.open_path(&second);
    for _ in 0..4 {
        w.frame(vec![]);
    }
    assert!(w.app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &second)), "the second file is shown");
    assert!(at_home(&w.app.cam), "a synchronous open too: {:?} vs {home:?}", w.app.cam);

    // Opened while the person is in a dialog: in a tab behind, at its Home view once it is shown.
    w.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    w.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    w.app.finish_sketch();
    w.app.cam.set_view(solidcraft_viewport::StandardView::Top);
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &third, false);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    w.app.start("solid.extrude");
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert!(w.app.dialog.is_some(), "Extrude opened while the file opens");
    let (tabs, active) = (w.app.docs.count(), w.app.docs.active);
    release.send(()).unwrap();
    frames_until(&mut w, "the open lands", |app| app.file_load.idle());
    assert_eq!((w.app.docs.count(), w.app.docs.active), (tabs + 1, active), "in a new tab, behind");
    crate::dialogs::cancel(&mut w.app);
    crate::documents::switch(&mut w.app, active + 1);
    for _ in 0..4 {
        w.frame(vec![]);
    }
    assert!(w.app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &third)), "the third file is shown");
    assert!(at_home(&w.app.cam), "a design opened behind too: {:?} vs {home:?}", w.app.cam);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Home view set where Y is up, opened where Z is up, shows the picture it was set with: the
/// same screen right, up and back, target and distance, in the opener's own up axis, which stays
/// theirs. It is not turned to the iso view by the change of up axis (#28968).
#[test]
fn a_home_view_set_with_another_up_axis_opens_as_it_was_seen() {
    use solidcraft_viewport::UpAxis;
    let dir = scratch("home-other-up");
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 10})).unwrap();
    let fov = solidcraft_viewport::Camera::default().fov;
    let camera = json!({"target": [3.0, 4.0, 5.0], "yaw": 0.7, "pitch": 0.25, "distance": 250.0, "fov": fov, "roll": 0.0, "up": "y"});
    s.execute("view.set_home", &json!({"camera": camera})).unwrap();
    let home = solidcraft_engine::view::home_view(&s).unwrap();
    assert_eq!(home.up, UpAxis::Y);
    let path = dir.join("y-up-home.solidcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": path})).unwrap();

    let mut w = Win::new();
    assert_eq!(w.app.ui.up_axis, UpAxis::Z, "opened where Z is up");
    w.app.open_path(&path);
    for _ in 0..4 {
        w.frame(vec![]);
    }
    let cam = w.app.cam;
    assert_eq!((cam.up, w.app.ui.up_axis), (UpAxis::Z, UpAxis::Z), "the opener's up axis stays theirs");
    let ((right, up, back), (home_right, home_up, home_back)) = (cam.basis(), home.basis());
    assert!(
        (right - home_right).len() < 1e-9 && (up - home_up).len() < 1e-9 && (back - home_back).len() < 1e-9,
        "seen as it was set: {cam:?} vs {home:?}"
    );
    assert!((cam.target - home.target).len() < 1e-9 && (cam.distance - home.distance).abs() < 1e-9, "{cam:?} vs {home:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design a newer SolidCraft saved opens in the window: the status line says so without a
/// dialog, Messages names what wasn't read, and editing that feature says why it can't be edited.
#[test]
fn a_newer_design_opens_with_a_notice_and_no_dialog() {
    let mut app = SolveApp::new(Session::default(), Default::default());
    let dir = scratch("newer_design");
    let mut design = solidcraft_engine_app::session();
    design.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&design.doc.to_json()).unwrap();
    let (reads, newer) = (solidcraft_engine::doc::format::FORMAT, solidcraft_engine::doc::format::FORMAT + 1);
    file["format"] = json!(solidcraft_engine::doc::format::format_string(newer));
    file["features"].as_array_mut().unwrap().push(json!({"id": 900, "name": "Lattice1", "type": "gyroid_lattice"}));
    let path = dir.join("newer.json");
    std::fs::write(&path, file.to_string()).unwrap();

    app.open_path(&path.to_string_lossy());

    let (text, _, error) = app.status.clone().unwrap();
    assert_eq!(text, format!("Saved by a newer SolidCraft (format {newer}, this version reads up to {reads}). If something's missing, update."));
    assert!(!error);
    assert!(app.dialog.is_none());
    assert!(app.messages.iter().any(|m| m.text.contains("Lattice1") && m.text.contains("Saving keeps it")));
    assert_eq!(app.session.model.state().bodies.len(), 1);
    app.edit_feature(900);
    let (text, _, error) = app.status.clone().unwrap();
    assert!(error && text.contains("gyroid_lattice"), "{text}");
    assert!(app.dialog.is_none() && !app.ui.palette_open);
}

#[test]
fn newer_drawing_notices_put_the_name_in_the_translated_sentence() {
    use solidcraft_engine::doc::format::DRAWING;

    let dir = scratch("newer_drawing_notice");
    let mut design = solidcraft_engine_app::session();
    design.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5})).unwrap();
    design.execute("drawing.create", &json!({"name": "Plate {format}"})).unwrap();
    let source = serde_json::from_str::<serde_json::Value>(&design.doc.to_json()).unwrap();
    for newer_format in [true, false] {
        let mut file = source.clone();
        let drawing = &mut file["drawings"][0];
        drawing["future_ink_type"] = json!("unreadable");
        let expected = if newer_format {
            let format = DRAWING.current() + 1;
            drawing["format"] = json!(DRAWING.format_string(format));
            format!("Format {format}")
        } else {
            let mut pending = DRAWING.pending_names();
            pending.push("future-ink".into());
            drawing["format_pending"] = json!(pending);
            "Änderung `future-ink`".into()
        };
        let path = dir.join(format!("drawing-{newer_format}.json"));
        std::fs::write(&path, file.to_string()).unwrap();

        let mut app = SolveApp::new(Session::default(), Default::default());
        app.preferences.language = "de".into();
        let _lang = solidcraft_ui_text::scope("de");
        app.open_path_with(&path.to_string_lossy(), &Default::default()).unwrap();

        let (text, _, error) = app.status.as_ref().unwrap();
        assert!(!error && text.starts_with("Die Zeichnung „Plate {format}“") && text.contains(&expected), "{text}");
        assert!(app.messages.iter().any(|message| {
            !message.error
                && message.text.starts_with("SolidCraft konnte")
                && message.text.contains("future_ink_type")
                && message.text.contains("in der Zeichnung „Plate {format}“")
        }));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A design with the data of a plugin that isn't installed opens as usual: the status line names
/// the plugin, and the data is kept as it came.
#[test]
fn a_design_with_a_missing_plugins_data_opens_and_names_the_plugin() {
    let mut app = SolveApp::new(Session::default(), Default::default());
    let dir = scratch("missing_plugin_data");
    app.session.plugin_state.plugins_dir = Some(dir.join("plugins"));
    let mut design = solidcraft_engine_app::session();
    design.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
    let meta = br#"{"plugin":"manufacture","name":"Manufacture","plugin_version":"1.4","format":3}"#;
    let data = design.doc_mut();
    data.plugin_data.insert("manufacture/meta.json".into(), meta.into());
    data.plugin_data.insert("manufacture/data.json".into(), br#"{"setups":[]}"#.into());
    let path = dir.join("with-data.sc");
    std::fs::write(&path, solidcraft_engine::io::write_design_container(&design.doc).unwrap()).unwrap();

    app.open_path(&path.to_string_lossy());

    let (text, _, error) = app.status.clone().unwrap();
    assert_eq!(text, "Contains Manufacture data (plugin 1.4). Install it to edit.");
    assert!(!error && app.dialog.is_none());
    assert_eq!(app.session.doc.plugin_data, design.doc.plugin_data);
}

/// Imported STEP bodies have no editor. Both edit entry points explain this without opening
/// the palette, changing its text, or leaving the timeline rolled back.
#[test]
fn editing_an_imported_body_reports_nothing_to_edit() {
    let dir = scratch("import-edit");
    let path = step_box(&dir);
    for double_click in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.open_path(&path);
        h.app.home.open = false;
        let feature = h.app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. })).unwrap();
        let (id, name) = (feature.id, feature.name.clone());
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4, "corner": [40,0,0]})).unwrap();
        h.settle();
        let before = h.app.session.doc.to_json();
        h.app.sbox.text = "kept search".into();
        if double_click {
            h.frames(4);
            h.step(&json!({"click": {"handle": format!("timeline:{name}")}, "double": true})).unwrap();
        } else {
            let reply = h.call("ui.editFeature", json!({"feature": id}));
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(reply["result"]["dialog"], serde_json::Value::Null, "{reply}");
            assert_eq!(reply["result"]["marker"], serde_json::Value::Null, "{reply}");
        }
        h.settle();
        assert!(!h.app.ui.palette_open, "no raw command palette");
        assert!(h.app.dialog.is_none() && h.app.editing_state.is_none());
        assert_eq!(h.app.sbox.text, "kept search");
        assert_eq!(h.app.session.doc.to_json(), before, "the timeline is restored");
        let (text, _, error) = h.app.status.as_ref().expect("a status explains the missing editor");
        assert_eq!(text, "Imported body: nothing to edit");
        assert!(!error, "an informational notice");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A STEP file of a 10 x 20 x 30 box in `dir`.
fn step_box(dir: &std::path::Path) -> String {
    let path = dir.join("box.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    path
}

/// Frames until `done`, with `what` said if it never is.
fn frames_until(w: &mut Win, what: &str, done: impl Fn(&SolveApp) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done(&w.app) {
        w.frame(vec![]);
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::yield_now();
    }
}

/// The next file operation's worker waits for the returned sender before it starts.
fn hold_next(w: &mut Win) -> (std::sync::mpsc::Receiver<std::thread::ThreadId>, std::sync::mpsc::Sender<()>) {
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    w.app.file_load.worker_gate = Some((started_tx, release_rx));
    (started_rx, release_tx)
}

fn bodies(app: &SolveApp) -> usize {
    app.session.world_state().map_or(0, |state| state.bodies.len())
}

#[test]
fn opening_a_file_from_home_shows_progress_and_cancel_until_the_design_lands() {
    let dir = scratch("home-open");
    let path = large_design(&dir, 0);
    for size in [vec2(1280.0, 720.0), vec2(640.0, 480.0)] {
        let mut w = Win::new();
        w.size = size;
        w.app.home.open = true;
        let (started, release) = hold_next(&mut w);
        crate::file_load::begin(&mut w.app, &path, false);
        started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        for _ in 0..3 {
            w.frame(vec![]);
        }
        assert!(w.app.home.open && w.app.file_load.busy(), "Home stays open while the worker waits");
        let cancel = crate::scenario::handle_at("file_loading:cancel").expect("Home shows the loading card's Cancel button");
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains(cancel), "Cancel is inside the window at {size:?}");
        assert!(crate::scenario::rect_of("operations:panel").is_none(), "Home has no operations panel");
        release.send(()).unwrap();
        frames_until(&mut w, "the file opened from Home lands", |app| app.file_load.idle());
        w.frame(vec![]);
        assert!(!w.app.home.open, "the loaded design replaces Home");
        assert_eq!(bodies(&w.app), 1);
        assert!(w.app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &path)));
        assert!(crate::scenario::handle_at("file_loading:cancel").is_none(), "the completed load's card disappears");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn returning_home_during_a_file_open_shows_cancel_and_preserves_the_current_design() {
    let dir = scratch("home-cancel");
    let path = large_design(&dir, 0);
    let mut w = Win::new();
    w.size = vec2(1280.0, 720.0);
    w.app.home.open = false;
    w.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    let original = w.app.session.doc.clone();
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &path, false);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert!(crate::scenario::rect_of("operations:panel").is_some(), "the workspace shows the operation");
    assert!(crate::scenario::handle_at("file_loading:cancel").is_none());
    w.app.home.open = true;
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert!(w.app.home.open && w.app.file_load.busy());
    assert!(crate::scenario::rect_of("operations:panel").is_none());
    let cancel = crate::scenario::handle_at("file_loading:cancel").expect("Cancel stays available after returning Home");
    w.gesture(&[cancel]);
    assert!(!w.app.file_load.busy(), "Home's Cancel button cancels the open");
    drop(release);
    w.frame(vec![]);
    assert!(w.app.home.open);
    assert!(std::sync::Arc::ptr_eq(&original, &w.app.session.doc));
    assert_eq!((w.app.docs.count(), bodies(&w.app)), (1, 1));
    assert!(crate::scenario::handle_at("file_loading:cancel").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// With the design usable (the default), a file opening is a row of the operations panel, not a
/// card over the design: the design takes edits meanwhile, and the file opens in a tab of its own
/// beside the edited design, which keeps the edits.
#[test]
fn a_file_opening_is_a_row_of_the_operations_panel_and_the_design_takes_edits_meanwhile() {
    let dir = scratch("usable-open");
    let path = large_design(&dir, 4);
    let mut w = Win::new();
    w.app.home.open = false;
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &path, false);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    for _ in 0..3 {
        w.frame(vec![]);
    }
    assert!(crate::scenario::handle_at("file_loading:cancel").is_none(), "no card over the design");
    let rows = crate::operations::current(&w.app);
    let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().to_string();
    assert!(rows.iter().any(|r| r.key.starts_with("file:") && r.label.contains(&name) && r.cancellable()), "{rows:?}");
    assert!(crate::scenario::rect_of("operations:panel").is_some(), "the panel shows it");
    // Waiting for files, the card shows it instead, and the panel doesn't again.
    w.app.preferences.file_operations_wait = true;
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert!(crate::scenario::handle_at("file_loading:cancel").is_some() && crate::scenario::rect_of("operations:panel").is_none());
    w.app.preferences.file_operations_wait = false;
    w.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).expect("the design takes edits while the file opens");
    let edited = w.app.session.doc.clone();
    release.send(()).unwrap();
    frames_until(&mut w, "the open lands", |app| app.file_load.idle());
    assert_eq!(w.app.docs.count(), 2, "a tab of its own");
    assert!(w.app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &path)));
    crate::documents::switch(&mut w.app, 0);
    assert!(std::sync::Arc::ptr_eq(&edited, &w.app.session.doc), "the edited design keeps its edits");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file that finishes opening while the person is in a dialog goes in a tab behind the one
/// shown: the dialog stays open on the design it was opened for, and the status says where the
/// file went.
#[test]
fn a_file_opened_while_a_dialog_is_open_goes_in_a_tab_behind() {
    let dir = scratch("open-behind");
    let path = large_design(&dir, 2);
    let mut w = Win::new();
    w.app.home.open = false;
    w.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    w.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    w.app.finish_sketch();
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &path, false);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    w.app.start("solid.extrude");
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert!(w.app.dialog.is_some(), "Extrude opened while the file opens");
    let design = w.app.session.doc.clone();
    release.send(()).unwrap();
    frames_until(&mut w, "the open lands", |app| app.file_load.idle());
    assert_eq!((w.app.docs.count(), w.app.docs.active), (2, 0), "in a new tab, behind");
    assert!(w.app.dialog.is_some() && std::sync::Arc::ptr_eq(&design, &w.app.session.doc), "the dialog stays on its design");
    assert!(w.app.status.as_ref().is_some_and(|(s, _, error)| !error && s.contains("new tab")), "{:?}", w.app.status);
    crate::dialogs::cancel(&mut w.app);
    crate::documents::switch(&mut w.app, 1);
    assert!(w.app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &path)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file opened in a tab behind keeps its warnings in Messages, as one shown at once does.
#[test]
fn a_file_opened_behind_a_dialog_keeps_its_warnings_in_messages() {
    let dir = scratch("open-behind-warnings");
    let path = dir.join("triangle.obj");
    std::fs::write(&path, "v 0 0 0\nv 10 0 0\nv 0 10 0\nv 1 nope 2\nf 1 2 3\n").unwrap();
    let mut w = Win::new();
    w.app.home.open = false;
    let (started, release) = hold_next(&mut w);
    w.app.open_path_async_with_options(&path.to_string_lossy(), json!({"units": "mm"}));
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    w.app.start("sketch.create");
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert!(w.app.dialog.is_some(), "a dialog opened while the file opens");
    release.send(()).unwrap();
    frames_until(&mut w, "the open lands", |app| app.file_load.idle());
    assert_eq!((w.app.docs.count(), w.app.docs.active), (2, 0), "in a new tab, behind");
    let kept = w.app.messages.iter().filter(|m| m.text.contains("could not be read and were left out")).count();
    assert_eq!(kept, 1, "{:?}", w.app.messages.iter().map(|m| &m.text).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An insert whose design changes while it runs runs again for the design as it is, and lands
/// after the edit: the edit and the inserted body are both there.
#[test]
fn an_insert_runs_again_for_a_design_edited_meanwhile_and_lands_after_the_edit() {
    let dir = scratch("insert-again");
    let step = step_box(&dir);
    let mut w = Win::new();
    // Its queue, not the import options asked before a STEP file is read (`import_options`).
    w.app.preferences.ask_import_options = false;
    w.app.home.open = false;
    w.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-50, 0, 0]})).unwrap();
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &step, true);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    w.frame(vec![]);
    w.app.run("solid.sphere", json!({"diameter": 4, "center": [-80, 0, 0]})).expect("an edit while the file is inserted");
    let key = crate::operations::current(&w.app).into_iter().find(|r| r.key.starts_with("file:")).unwrap().key;
    release.send(()).unwrap();
    // The same row while it runs again, then it lands.
    frames_until(&mut w, "the insert lands", |app| {
        let rows = crate::operations::current(app);
        assert!(app.file_load.idle() || rows.iter().any(|r| r.key == key), "one row throughout: {rows:?}");
        app.file_load.idle()
    });
    assert_eq!(bodies(&w.app), 3, "the box, the sphere added meanwhile and the inserted body: {:?}", w.app.status);
    assert_eq!(w.app.docs.count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A result waiting to land does not hold the file worker: another open runs meanwhile. Closing
/// the tab the waiting design belongs to answers its request instead of leaving it waiting.
#[test]
fn a_waiting_result_does_not_hold_the_queue_and_a_closed_tab_releases_it() {
    let dir = scratch("waiting-queue");
    let step = step_box(&dir);
    let other = large_design(&dir, 2);
    let mut w = Win::new();
    // Its queue, not the import options asked before a STEP file is read (`import_options`).
    w.app.preferences.ask_import_options = false;
    w.app.home.open = false;
    w.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    // An insert for the design in tab 0, with another tab shown when its result comes in.
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &step, true);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    crate::documents::open_tab(&mut w.app, solidcraft_engine_app::session()).unwrap();
    release.send(()).unwrap();
    frames_until(&mut w, "the insert is ready", |app| crate::operations::current(app).iter().any(|r| r.waiting));
    // An open runs while that result waits: the waiting one is out of the worker's way.
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &other, false);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    release.send(()).unwrap();
    frames_until(&mut w, "the open runs while the insert waits", |app| {
        app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &other))
            && crate::operations::current(app).iter().any(|r| r.waiting)
    });
    // Closing the waiting design's tab answers its request: nothing waits for it any more.
    crate::documents::close(&mut w.app, 0, true);
    frames_until(&mut w, "the waiting result is answered", |app| !crate::operations::current(app).iter().any(|r| r.waiting) && app.file_load.idle());
    assert_eq!(w.app.docs.count(), 1, "the closed tab released its request");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An insert for a design whose tab is no longer shown waits, ready, for it: the design shown
/// gets nothing; showing the tab again lands it there.
#[test]
fn an_insert_waits_for_its_designs_tab() {
    let dir = scratch("insert-tab");
    let step = step_box(&dir);
    let mut w = Win::new();
    // Its queue, not the import options asked before a STEP file is read (`import_options`).
    w.app.preferences.ask_import_options = false;
    w.app.home.open = false;
    w.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-50, 0, 0]})).unwrap();
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &step, true);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    crate::documents::open_tab(&mut w.app, solidcraft_engine_app::session()).unwrap();
    release.send(()).unwrap();
    frames_until(&mut w, "the insert is ready", |app| crate::operations::current(app).iter().any(|r| r.waiting));
    for _ in 0..5 {
        w.frame(vec![]);
    }
    assert_eq!(bodies(&w.app), 0, "the design shown gets nothing");
    assert!(crate::operations::current(&w.app).iter().any(|r| r.waiting && r.status().is_some()), "it says it is ready");
    crate::documents::switch(&mut w.app, 0);
    frames_until(&mut w, "the insert lands in its own design", |app| app.file_load.idle());
    assert_eq!(bodies(&w.app), 2, "{:?}", w.app.status);
    crate::documents::switch(&mut w.app, 1);
    assert_eq!(bodies(&w.app), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A control-channel insert stuck in `Land::Wait` times out with the blocking cause instead of
/// hanging indefinitely, while a user-initiated insert keeps waiting past the timeout (#35921).
#[test]
fn control_insert_waiting_times_out_with_cause_while_ui_insert_keeps_waiting() {
    let dir = scratch("waiting-timeout");
    let step = step_box(&dir);
    let mut w = Win::new();
    w.app.preferences.ask_import_options = false;
    w.app.preferences.file_operations_wait = false;
    w.app.file_load.waiting_timeout = std::time::Duration::from_millis(20);
    w.app.home.open = false;
    w.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    w.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    w.app.finish_sketch();

    // 1. Control insert waiting because its target tab is not active.
    let (started, release) = hold_next(&mut w);
    let (req, reply_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "file.insert_step", "params": {"path": step}}));
    assert!(crate::file_load::control(&mut w.app, req).is_none());
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    crate::documents::open_tab(&mut w.app, solidcraft_engine_app::session()).unwrap();
    release.send(()).unwrap();
    frames_until(&mut w, "the control insert waits for tab 0", |app| crate::operations::current(app).iter().any(|r| r.waiting));
    std::thread::sleep(std::time::Duration::from_millis(30));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let reply = loop {
        w.frame(vec![]);
        if let Ok(reply) = reply_rx.try_recv() {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "the waiting control insert timed out");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(reply["ok"], false, "{reply}");
    let err = reply["error"].as_str().unwrap_or_default();
    assert!(err.contains("timed out waiting to apply file.insert_step"), "{err}");
    assert!(err.contains("target design tab is not active"), "{err}");
    assert!(w.app.file_load.idle(), "timed out insert leaves waiting");
    assert!(w.app.status.as_ref().is_some_and(|(s, _, is_err)| *is_err && s.contains("target design tab is not active")), "{:?}", w.app.status);

    // 2. Control insert on the active tab waiting because a modal dialog is open.
    crate::documents::switch(&mut w.app, 0);
    let (started, release) = hold_next(&mut w);
    let (req, reply_rx) = crate::control::ControlRequest::new("engine.execute", json!({"command": "file.insert_step", "params": {"path": step}}));
    assert!(crate::file_load::control(&mut w.app, req).is_none());
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    w.app.start("solid.extrude");
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert!(w.app.dialog.is_some(), "Extrude dialog opened while the insert runs");
    release.send(()).unwrap();
    frames_until(&mut w, "the control insert waits for the dialog", |app| crate::operations::current(app).iter().any(|r| r.waiting));
    std::thread::sleep(std::time::Duration::from_millis(30));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let reply = loop {
        w.frame(vec![]);
        if let Ok(reply) = reply_rx.try_recv() {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "the dialog-blocked control insert timed out");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(reply["ok"], false, "{reply}");
    let err = reply["error"].as_str().unwrap_or_default();
    assert!(err.contains("timed out waiting to apply file.insert_step"), "{err}");
    assert!(err.contains("modal dialog open"), "{err}");
    assert!(!err.contains("target design tab is not active"), "{err}");
    assert!(w.app.dialog.is_some(), "timing out the insert does not close the user's dialog");
    assert!(w.app.file_load.idle());

    // 3. User-initiated insert (reply.is_none()) keeps waiting past the timeout.
    crate::dialogs::cancel(&mut w.app);
    w.frame(vec![]);
    let (started, release) = hold_next(&mut w);
    crate::file_load::begin(&mut w.app, &step, true);
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    w.app.start("solid.extrude");
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert!(w.app.dialog.is_some(), "Extrude dialog opened while the UI insert runs");
    release.send(()).unwrap();
    frames_until(&mut w, "the UI insert waits for the dialog", |app| crate::operations::current(app).iter().any(|r| r.waiting));
    std::thread::sleep(std::time::Duration::from_millis(50));
    for _ in 0..5 {
        w.frame(vec![]);
    }
    assert!(crate::operations::current(&w.app).iter().any(|r| r.waiting), "a UI insert keeps waiting past the timeout");
    assert!(!w.app.file_load.idle());
    crate::dialogs::cancel(&mut w.app);
    frames_until(&mut w, "the UI insert lands once the dialog closes", |app| app.file_load.idle());
    assert!(bodies(&w.app) >= 1, "{:?}", w.app.status);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A control-channel `drawing.export` writing a file (`Kind::ExportSheet` with a non-empty `path`)
/// lands immediately (`Land::Now`) instead of entering `waiting` and risking a false timeout after
/// the file is already written.
#[test]
fn control_sheet_export_to_file_lands_immediately_without_waiting() {
    let dir = scratch("sheet-export-now");
    let mut w = Win::new();
    w.app.preferences.file_operations_wait = false;
    w.app.home.open = false;
    w.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    w.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    w.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    w.app.finish_sketch();
    w.app.run("drawing.create", json!({})).unwrap();
    w.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:2", "position_mm": [150, 150]})).unwrap();
    // 1. Worker finishes while another tab is active.
    let svg_tab = dir.join("other-tab.svg").to_string_lossy().into_owned();
    let (started, release) = hold_next(&mut w);
    let (req, reply_rx) = crate::control::ControlRequest::new(
        "engine.execute",
        json!({"command": "drawing.export", "params": {"sheet": "Sheet 1", "format": "svg", "path": svg_tab}}),
    );
    assert!(crate::file_load::control(&mut w.app, req).is_none());
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    crate::documents::open_tab(&mut w.app, solidcraft_engine_app::session()).unwrap();
    release.send(()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let reply = loop {
        w.frame(vec![]);
        assert!(!crate::operations::current(&w.app).iter().any(|r| r.waiting), "file-writing drawing.export must never enter waiting");
        if let Ok(reply) = reply_rx.try_recv() {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "sheet export finished on inactive tab");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(std::path::Path::new(&svg_tab).exists());
    assert!(w.app.file_load.idle());

    // 2. Worker finishes while a modal dialog is open on the active tab.
    crate::documents::switch(&mut w.app, 0);
    // The design comes back in its drawing (#44004); Extrude opens in the model.
    crate::drawing_workspace::enter(&mut w.app, false).unwrap();
    let svg_dialog = dir.join("dialog.svg").to_string_lossy().into_owned();
    let (started, release) = hold_next(&mut w);
    let (req, reply_rx) = crate::control::ControlRequest::new(
        "engine.execute",
        json!({"command": "drawing.export", "params": {"sheet": "Sheet 1", "format": "svg", "path": svg_dialog}}),
    );
    assert!(crate::file_load::control(&mut w.app, req).is_none());
    started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    w.app.start("solid.extrude");
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert!(w.app.dialog.is_some(), "Extrude dialog opened while the sheet exports");
    release.send(()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let reply = loop {
        w.frame(vec![]);
        assert!(!crate::operations::current(&w.app).iter().any(|r| r.waiting), "file-writing drawing.export must never enter waiting");
        if let Ok(reply) = reply_rx.try_recv() {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "sheet export finished behind modal dialog");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(std::path::Path::new(&svg_dialog).exists());
    assert!(w.app.dialog.is_some(), "landing the export does not close the user's dialog");
    assert!(w.app.file_load.idle());
    crate::dialogs::cancel(&mut w.app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The offer to stand a just-opened part up weighs how its bodies rest, which meshes them. While
/// an open meshes the bodies beside the window, meshing them for the offer waited for that work:
/// the window stood still for over a second on a large assembly. The offer is now worked out
/// beside the window and made on a later frame, and a design changed meanwhile gets none.
#[test]
fn the_stand_up_offer_waits_beside_the_window_for_the_bodies_meshed_on_open() {
    let dir = scratch("stand-up-later");
    let path = dir.join("on_its_back.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    // Tall in Z, thin in Y: it rests on faces across Y, a Y-up part lying on its back here.
    src.execute("solid.box", &json!({"length": 10, "width": 5, "height": 40})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'")).unwrap();
    let opened = |w: &mut Win| {
        let result = w.app.session.execute("file.insert_step", &json!({"path": path})).unwrap();
        crate::open_meshing::start(&mut w.app, None);
        assert!(crate::open_meshing::active(&w.app), "the bodies are being meshed");
        crate::stand_up::offer(&mut w.app, &path, &[], Some(&result));
        assert!(w.app.stand_up.is_none() && w.app.stand_up_later.is_some(), "not made on the window thread while the bodies are meshed");
    };
    let mut w = Win::new();
    assert_eq!(w.app.preferences.stand_up_unknown, crate::prefs::StandUpUnknown::Note);
    opened(&mut w);
    for _ in 0..10_000 {
        w.frame(vec![]);
        if w.app.stand_up.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(w.app.stand_up.is_some() && w.app.stand_up_note, "the note is offered once the estimate is made");
    assert!(w.app.stand_up_later.is_none());
    // Changed before the estimate is made: no offer.
    let mut w = Win::new();
    opened(&mut w);
    w.app.session.execute("solid.box", &json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0]})).unwrap();
    w.frame(vec![]);
    assert!(w.app.stand_up.is_none() && w.app.stand_up_later.is_none(), "a changed design is not offered");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An offer still waiting for its estimate stays with its design through a tab switch (#6990). The
/// switch moves the design's revision on, which read as a change to the design and dropped the
/// offer: of several files opened at once, only the last was offered.
#[test]
fn a_waiting_stand_up_offer_waits_with_its_design_through_a_tab_switch() {
    let dir = scratch("stand-up-later-tabs");
    let path = dir.join("on_its_back.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 10, "width": 5, "height": 40})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'")).unwrap();
    let mut w = Win::new();
    let result = w.app.session.execute("file.insert_step", &json!({"path": path})).unwrap();
    crate::open_meshing::start(&mut w.app, None);
    crate::stand_up::offer(&mut w.app, &path, &[], Some(&result));
    assert!(w.app.stand_up_later.is_some(), "the offer waits for its estimate");
    crate::documents::new_design(&mut w.app);
    assert!(w.app.stand_up_later.is_none(), "it waits in the other design's tab");
    w.frame(vec![]);
    crate::documents::switch(&mut w.app, 0);
    frames_until(&mut w, "the offer is made", |app| app.stand_up_later.is_none());
    assert!(w.app.stand_up.is_some() && w.app.stand_up_note, "the file is offered once its tab is shown again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An offer waiting for its estimate is not made when the offer was turned off meanwhile, and a
/// file from another program gets no estimate at all when such files get no offer.
#[test]
fn a_waiting_stand_up_offer_follows_the_preferences_when_it_is_made() {
    let dir = scratch("stand-up-later-prefs");
    let path = dir.join("on_its_back.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 10, "width": 5, "height": 40})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'")).unwrap();
    let opened = |w: &mut Win| {
        let result = w.app.session.execute("file.insert_step", &json!({"path": path})).unwrap();
        crate::open_meshing::start(&mut w.app, None);
        crate::stand_up::offer(&mut w.app, &path, &[], Some(&result));
    };
    // Turned off while the estimate is made: no offer.
    let mut w = Win::new();
    opened(&mut w);
    assert!(w.app.stand_up_later.is_some());
    w.app.preferences.offer_stand_up = false;
    for _ in 0..10_000 {
        w.frame(vec![]);
        if w.app.stand_up_later.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(w.app.stand_up_later.is_none() && w.app.stand_up.is_none(), "an offer turned off meanwhile is not made");
    // Another program's files get no offer: nothing waits for an estimate.
    let mut w = Win::new();
    w.app.preferences.stand_up_unknown = crate::prefs::StandUpUnknown::Off;
    opened(&mut w);
    assert!(w.app.stand_up_later.is_none() && w.app.stand_up.is_none(), "no estimate for an offer that won't be made");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scenario's `settle` waits for the stand-up estimate too, not only for the open's meshing:
/// on a busy machine the estimate's thread can finish frames after the meshing, and a test that
/// read the offer then found none (`tests/stand_up_offer.rs`, under full CI load).
#[test]
fn settle_waits_for_the_stand_up_estimate_after_the_bodies_are_meshed() {
    let dir = scratch("stand-up-settle");
    let path = dir.join("on_its_back.step").to_string_lossy().to_string();
    let mut src = solidcraft_engine_app::session();
    src.execute("solid.box", &json!({"length": 10, "width": 5, "height": 40})).unwrap();
    src.execute("file.export", &json!({"path": path})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'")).unwrap();
    let mut h = crate::scenario::Harness::new();
    // This test is about the estimate, not the import-options window it would ask first.
    h.app.preferences.ask_import_options = false;
    // Still running for more frames than `settle` ran once the meshing was done.
    crate::stand_up::hold_estimate(30);
    h.app.open_path_async(&path);
    h.settle();
    assert!(h.app.stand_up_later.is_none(), "settled with the estimate still being made");
    assert!(h.app.stand_up.is_some() && h.app.stand_up_note, "the note is offered once settled");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design 0.40.0 saved, with many areas picked by a number that may mean another one now: the status line
/// names three of the steps and counts the rest, and Messages has one message with all of them.
#[test]
fn an_older_design_with_many_areas_to_check_says_so_once() {
    use solidcraft_engine::doc::old_profile_places::PicksToCheck;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures/equal-areas-0.40.0.sc");
    let mut window = Win::new();
    window.app.open_path_with(&path.to_string_lossy(), &serde_json::Map::new()).unwrap();
    let messages: Vec<&str> = window.app.messages.iter().map(|m| m.text.as_str()).collect();
    let all: Vec<_> = messages.iter().filter_map(|text| PicksToCheck::read(text)).collect();
    let [all] = &all[..] else { panic!("{messages:?}") };
    assert!(all.more == 0 && all.steps.len() > 50, "{all:?}");
    let status = &window.app.status.as_ref().unwrap().0;
    let named = format!("`{}` and {} more: check which areas", all.steps[..3].join("`, `"), all.steps.len() - 3);
    assert!(status.contains(&named), "{status}");
    assert!(!status.contains(&format!("`{}`", all.steps[3])), "{status}");
}

/// An OBJ file with a line that can't be read opens with a warning. The web's open
/// (`open_path_with`, which reads the file before it returns) says it on the status line as the
/// desktop's staged open does: before, only the desktop said it.
#[test]
fn an_opened_files_import_warnings_are_said_on_the_web_as_on_the_desktop() {
    let dir = scratch("open-warnings");
    let path = dir.join("triangle.obj");
    std::fs::write(&path, "v 0 0 0\nv 10 0 0\nv 0 10 0\nv 1 nope 2\nf 1 2 3\n").unwrap();
    let path = path.to_string_lossy().into_owned();

    let mut web = Win::new();
    let warned = tr!("ui.import_warning_status", count = "1", warning = "1 vertex or face line(s) could not be read and were left out");
    // In millimetres, so the desktop's open asks no unit first.
    let units = json!({"units": "mm"});
    web.app.open_path_with(&path, units.as_object().unwrap()).unwrap();
    assert_eq!(web.app.session.model.state().bodies.len(), 1);
    assert_eq!(web.app.status.as_ref().map(|s| (s.0.as_str(), s.2)), Some((warned.as_str(), false)));

    let mut desktop = Win::new();
    desktop.app.open_path_async_with_options(&path, units);
    // Read on another thread; it lands in a later frame.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desktop.app.file_load.busy() || desktop.app.session.model.state().bodies.is_empty() {
        desktop.frame(vec![]);
        assert!(std::time::Instant::now() < deadline, "the open finishes");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(desktop.app.status.as_ref().map(|s| (s.0.as_str(), s.2)), Some((warned.as_str(), false)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The status line has room for the first warning only: the others are read in Messages, after
/// a web or desktop open and after a drawing goes into a sketch.
#[test]
fn every_import_warning_is_kept_in_messages() {
    let dir = scratch("every-warning");
    let path = dir.join("triangle.obj");
    std::fs::write(&path, "v 0 0 0\nv 10 0 0\nv 0 10 0\nv 1 nope 2\nf 1 2 3\nl 1 2\n").unwrap();
    let path = path.to_string_lossy().into_owned();
    let second = "1 line (l) element(s) are not faces and were left out";
    let kept = |w: &Win, text: &str| w.app.messages.iter().any(|m| m.text == text);
    let units = json!({"units": "mm"});

    let mut web = Win::new();
    web.app.open_path_with(&path, units.as_object().unwrap()).unwrap();
    assert!(kept(&web, second), "web open");

    let mut desktop = Win::new();
    desktop.app.open_path_async_with_options(&path, units);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desktop.app.file_load.busy() || desktop.app.session.model.state().bodies.is_empty() {
        desktop.frame(vec![]);
        assert!(std::time::Instant::now() < deadline, "the open finishes");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(kept(&desktop, second), "desktop open");

    let svg = concat!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20mm\" height=\"20mm\" viewBox=\"0 0 20 20\">",
        "<rect width=\"5\" height=\"5\"/><image width=\"1\" height=\"1\" href=\"p.png\"/><use href=\"#nothing\"/></svg>"
    );
    let drawing = dir.join("drawing.svg");
    std::fs::write(&drawing, svg).unwrap();
    let mut sketch = Win::new();
    sketch.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    sketch.app.run("sketch.insert_svg", json!({"path": drawing.to_string_lossy()})).unwrap();
    assert!(kept(&sketch, "1 <use> element(s) point at an id the file does not hold and were left out"), "sketch.insert_svg");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Use the engine's original component, including its existing unsupported, invalid-input and
/// trap cases: the refusal requires no new WIT variant or importer rebuild.
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_window(tag: &str, input: &[u8], message: &str) -> (crate::scenario::Harness, String) {
    let mut h = crate::scenario::Harness::new();
    let dir = h.dir.join(tag);
    let plugin = dir.join("plugins/sample");
    std::fs::create_dir_all(&plugin).unwrap();
    let (package, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
    let fixture = include_str!("../../engine/src/plugin/importer_fixture.wat")
        .replace("__PACKAGE__", package)
        .replace("__VERSION__", version)
        .replace("the model has no solids", message)
        .replace("i32.const 3104", "i32.const 4096")
        .replace("i32.const 23", &format!("i32.const {}", message.len()));
    std::fs::write(plugin.join("importer.wasm"), wat::parse_str(fixture).unwrap()).unwrap();
    std::fs::write(
        plugin.join("plugin.json"),
        json!({
            "id":"sample", "name":"Sample Importer", "version":"1", "capabilities":["formats@0.1"],
            "runtime":{"module":"importer.wasm", "commands":[],
                "entries":[{"name":"convert", "kind":"importer", "extensions":["smp"]}],
                "limits":{"fuel":10000000,"memory_mib":2,"deadline_ms":5000}}
        })
        .to_string(),
    )
    .unwrap();
    h.app.session.plugin_state.plugins_dir = Some(dir.join("plugins"));
    let path = dir.join("refused.smp");
    std::fs::write(&path, input).unwrap();
    (h, path.to_string_lossy().into_owned())
}

#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn finish_import(h: &mut crate::scenario::Harness) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !h.app.file_load.idle() || h.app.file_picker_busy() {
        assert!(std::time::Instant::now() < deadline, "import finished");
        h.frames(1);
        std::thread::yield_now();
    }
    h.frames(4);
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_refusal_from_file_open_and_drop_shows_an_acknowledgeable_dialog() {
    for dropped in [false, true] {
        let (mut h, path) = importer_window(if dropped { "drop" } else { "open" }, b"U", "the model has no solids");
        let before = h.app.session.doc.to_json();
        if dropped {
            h.app.drop_path(&path);
        } else {
            h.step(&json!({"choose_file":path})).unwrap();
            h.app.start("doc.open");
        }
        finish_import(&mut h);
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(h.widget("Sample Importer").is_some(), "the refusal names the plugin in the dialog");
        assert!(h.widget("the model has no solids").is_some(), "the plugin's message is visible");
        if !dropped {
            let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-import-refusal");
            h.ctx = crate::fonts::test_context();
            h.ctx.enable_accesskit();
            solidcraft_theme::apply(&h.ctx);
            let mut textures = std::collections::HashMap::new();
            let mut output = egui::FullOutput::default();
            let bounds = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
            for _ in 0..8 {
                output = h.ctx.run_ui(RawInput { screen_rect: Some(bounds), focused: true, ..Default::default() }, |ui| {
                    h.app.logic(ui.ctx());
                    h.app.ui(ui);
                });
                crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                output.textures_delta.clear();
            }
            std::fs::create_dir_all(&dir).unwrap();
            crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures).save(dir.join("dialog.png")).unwrap();
        }
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        h.frames(3);
        assert!(h.widget("the model has no solids").is_none(), "OK dismisses the refusal");
    }
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn programmatic_importer_refusals_open_no_dialog() {
    let (mut h, path) = importer_window("quiet-programmatic", b"U", "the model has no solids");
    let before = h.app.session.doc.to_json();
    let (reply, _) = h.call_queued("engine.execute", json!({"command":"doc.open","params":{"path":path}}));
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["plugin_error"], json!({"kind":"unsupported","plugin":"Sample Importer","reason":"the model has no solids"}));
    h.frames(3);
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.widget("the model has no solids").is_none(), "no dialog shows the refusal");
    assert!(crate::scenario::handle_at("dialog:OK").is_none());
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_refusal_from_home_can_be_acknowledged_without_leaving_home() {
    let (mut h, path) = importer_window("home-refusal", b"U", "the model has no solids");
    h.app.home.open = true;
    h.step(&json!({"choose_file":path})).unwrap();
    h.app.start("doc.open");
    finish_import(&mut h);
    assert!(h.app.home.open);
    assert!(h.widget("Sample Importer").is_some());
    assert!(h.widget("the model has no solids").is_some());
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.frames(3);
    assert!(h.app.home.open);
    assert!(h.widget("the model has no solids").is_none());
    assert!(crate::scenario::handle_at("dialog:OK").is_none());
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn queued_importer_refusals_each_wait_for_acknowledgement() {
    let (mut h, first) = importer_window("queued-refusals", b"U", "the model has no solids");
    h.app.home.open = false;
    let second = h.dir.join("second.smp");
    std::fs::write(&second, b"U").unwrap();
    h.app.open_path_async(&first);
    h.app.open_path_async(&second.to_string_lossy());
    finish_import(&mut h);
    assert!(h.widget("the model has no solids").is_some());
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.frames(3);
    assert!(h.widget("the model has no solids").is_some(), "the second refusal still needs acknowledgement");
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.frames(3);
    assert!(h.widget("the model has no solids").is_none());
    assert!(crate::scenario::handle_at("dialog:OK").is_none());
}

/// An importer built against the first plugin API reported a refusal as invalid input, and its
/// reason is as useful as an unsupported refusal's: it stays on screen until acknowledged.
#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_invalid_input_refusal_keeps_the_plugins_reason_on_screen() {
    let message = "could not open placed_cubes.sldasm: none of the assembly's parts could be found or read; if they are elsewhere, give the project folder that holds them";
    let (mut h, path) = importer_window("invalid-input-refusal", b"I", message);
    h.app.home.open = false;
    h.app.open_path_async(&path);
    finish_import(&mut h);
    assert!(h.widget("Sample Importer").is_some(), "the failure names the plugin");
    assert!(h.widget("Import failed").is_some(), "the dialog is titled for a failed import");
    assert!(h.widget(message).is_some(), "the plugin's reason is readable, not only in the status line");
    assert!(crate::scenario::handle_at("dialog:OK").is_some(), "the refusal stays open until acknowledged");
    assert!(h.app.status.as_ref().is_some_and(|status| status.0.contains(message) && status.2), "the status line still says it too");
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.frames(3);
    assert!(h.widget(message).is_none(), "OK dismisses the refusal");
    assert!(crate::scenario::handle_at("dialog:OK").is_none());
}

/// An import that began on Home reopens Home when it fails, so the person is not left on an
/// empty workspace; an edit made while it ran keeps its design on screen instead.
#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn a_refused_import_from_home_leaves_an_edited_design_on_screen() {
    let (mut h, path) = importer_window("home-edited", b"I", "the model has no solids");
    // The toolbar closes Home before the file is chosen and remembers where Open started.
    h.app.home.open = false;
    h.app.file_load.home_at_start = true;
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    h.app.file_load.worker_gate = Some((started_tx, release_rx));
    h.app.open_path_async(&path);
    started_rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the import worker started");
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5})).expect("the design is editable while the import runs");
    release_tx.send(()).expect("release the import worker");
    finish_import(&mut h);
    assert!(!h.app.home.open, "an edit made during the import stays on screen");
    assert!(h.widget("the model has no solids").is_some(), "the refusal still explains itself");
}

/// A trap is not a refusal, but an interactive import that failed still keeps the plugin's
/// explanation on screen, not only in the status line, until the person acknowledges it.
#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_trap_keeps_its_reason_on_screen() {
    let (mut h, path) = importer_window("trap", b"T", "the model has no solids");
    h.app.open_path_async(&path);
    finish_import(&mut h);
    let status = h.app.status.as_ref().expect("the status line still says it").clone();
    assert!(status.0.contains("it stopped on an error inside the plugin"), "{}", status.0);
    assert!(status.2);
    let reason = status.0.split_once("refused.smp: ").expect("the status names the file and its reason").1.to_string();
    assert!(h.widget("Sample Importer").is_some(), "the dialog names the plugin");
    assert!(h.widget(&reason).is_some(), "the dialog shows the whole reason: {reason:?}");
    assert!(crate::scenario::handle_at("dialog:OK").is_some());
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.frames(3);
    assert!(h.widget(&reason).is_none(), "OK dismisses it");
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_refusal_from_a_programmatic_open_never_opens_a_dialog() {
    let (mut h, path) = importer_window("programmatic", b"U", "the model has no solids");
    let reply = h.app.open_path_answered(&path);
    finish_import(&mut h);
    let reply = reply.try_recv().unwrap();
    assert_eq!(reply["ok"], false);
    assert!(reply["error"].as_str().unwrap().contains("the model has no solids"));
    assert_eq!(reply["plugin_error"], json!({"kind":"unsupported","plugin":"Sample Importer","reason":"the model has no solids"}));
    assert!(crate::scenario::handle_at("dialog:OK").is_none());
    let (reply, _) = h.call_queued("engine.execute", json!({"command":"doc.open","params":{"path":path}}));
    assert_eq!(reply["ok"], false);
    assert!(reply["error"].as_str().unwrap().contains("the model has no solids"));
    assert_eq!(reply["plugin_error"], json!({"kind":"unsupported","plugin":"Sample Importer","reason":"the model has no solids"}));
    assert!(crate::scenario::handle_at("dialog:OK").is_none());
    assert!(h.app.run("doc.open", json!({"path":path})).unwrap_err().contains("the model has no solids"));
    h.frames(3);
    assert!(crate::scenario::handle_at("dialog:OK").is_none());
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_refusal_renders_the_plugins_message_as_plain_text() {
    let message = "Open in [the plugin](https://example.test/help); {plugin} <b>details</b>";
    let (mut h, path) = importer_window("plain-text", b"U", message);
    h.app.home.open = false;
    h.app.open_path_async(&path);
    finish_import(&mut h);
    assert!(h.widget(message).is_some(), "markup and placeholders are kept verbatim");
    let tree = h.output.accesskit_update.as_ref().unwrap();
    assert!(!tree.nodes.iter().any(|(_, node)| node.role() == egui::accesskit::Role::Link), "the message never becomes a link");
    assert!(crate::scenario::handle_at("dialog:OK").is_some());
    assert!(crate::scenario::handle_at("dialog:Cancel").is_none());
}

/// The existing original importer fixture copies the input file into a design. Check the exact
/// options bytes at the guest boundary so accidental memory injection fails the open.
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn importer_with_expected_options(h: &mut crate::scenario::Harness, expected: serde_json::Value) -> String {
    let folder = h.dir.join("plugins/sample");
    std::fs::create_dir_all(&folder).unwrap();
    let (package, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
    let fixture = include_str!("../../engine/src/plugin/importer_fixture.wat")
        .replace("\r\n", "\n")
        .replace("__PACKAGE__", package)
        .replace("__VERSION__", version);
    let signature = "(func $import (;3;) (type 3) (param i32 i32 i32 i32 i64 i32 i32) (result i32)\n";
    assert!(fixture.contains(signature));
    let bytes = expected.to_string().into_bytes();
    let mut check = format!("      local.get 6\n      i32.const {}\n      i32.ne\n      if\n        unreachable\n      end\n", bytes.len());
    for (offset, byte) in bytes.iter().enumerate() {
        check.push_str(&format!(
            "      local.get 5\n      i32.load8_u offset={offset}\n      i32.const {byte}\n      i32.ne\n      if\n        unreachable\n      end\n"
        ));
    }
    let fixture = fixture.replacen(signature, &format!("{signature}{check}"), 1);
    std::fs::write(folder.join("importer.wasm"), wat::parse_str(fixture).unwrap()).unwrap();
    let manifest = json!({"id":"sample","name":"Sample Importer","version":"1","capabilities":["formats@0.1"],"runtime":{
        "module":"importer.wasm","commands":[],"entries":[{"name":"convert","kind":"importer","extensions":["smp"],
            "input_schema":{"type":"object","properties":{"size":{"type":"integer","minimum":1,"maximum":10,"default":2}}}}],
        "limits":{"fuel":10000000,"memory_mib":2,"deadline_ms":5000,"stack_kib":16384}}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    h.app.session.plugin_state.plugins_dir = Some(h.dir.join("plugins"));
    h.app
        .preferences
        .plugin_importer_options
        .insert("sample".into(), [("convert".into(), crate::plugin_menu::ImporterMemory::new(json!({"size":7}), false))].into());
    let path = h.dir.join("bracket.smp");
    std::fs::write(&path, solidcraft_engine::io::write_design(&solidcraft_engine_app::session().doc).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// Join the dialog's bounded file reader, so its form is ready to run.
fn wait_for_file_facts(h: &mut crate::scenario::Harness) {
    for _ in 0..500 {
        h.frames(1);
        if h.app.plugin_menu.dialog().is_some_and(|dialog| dialog.file.is_some()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the file's facts never arrived");
}

/// Turn the sample importer entry's own **Remember these options** choice on or off.
fn remember_importer(h: &mut crate::scenario::Harness, on: bool) {
    h.app.preferences.plugin_importer_options.get_mut("sample").unwrap().get_mut("convert").unwrap().remember = on;
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn file_open_and_drop_share_the_remembered_importer_dialog_and_run_its_options() {
    let mut h = crate::scenario::Harness::new();
    let path = importer_with_expected_options(&mut h, json!({"size":7}));
    remember_importer(&mut h, true);
    h.app.open_chosen_file(&path);
    wait_for_file_facts(&mut h);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap(), json!({"size":7}));
    assert!(h.app.file_load.idle(), "choosing a file only opens the form");
    h.app.plugin_menu.dialogs.clear();
    h.app.drop_path(&path);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().source.as_deref(), Some(path.as_str()));
    wait_for_file_facts(&mut h);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap(), json!({"size":7}));
    crate::plugin_menu::run(&mut h.app).unwrap();
    assert_eq!(h.app.file_load.current_request().unwrap().options["options"], json!({"size":7}));
    assert_eq!(h.app.file_load.current_request().unwrap().path, path);
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn file_open_and_drop_import_directly_until_remembering_is_enabled() {
    // 0: stored values with the checkbox never ticked; 1: ticked then unticked; 2: nothing stored.
    for variant in 0..3 {
        let explicitly_disabled = variant == 1;
        for dropped in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let path = importer_with_expected_options(&mut h, json!({"size":2}));
            if variant == 2 {
                h.app.preferences.plugin_importer_options.clear();
            }
            if explicitly_disabled {
                remember_importer(&mut h, true);
                remember_importer(&mut h, false);
            }
            let memory = h.app.preferences.plugin_importer_options.clone();
            assert!(!crate::plugin_menu::offer_import(&mut h.app, &path));
            if dropped {
                h.app.drop_path(&path);
            } else {
                h.app.open_chosen_file(&path);
            }
            assert!(h.app.plugin_menu.dialogs.is_empty(), "no extra Run action when remembering is off");
            let request = h.app.file_load.current_request().expect("the direct import was started");
            assert_eq!(request.path, path);
            assert!(!request.options.contains_key("options"), "remembered values do not enter the direct open");
            assert_eq!(h.app.preferences.plugin_importer_options, memory);
        }
    }
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn unrenderable_importer_schemas_keep_file_open_and_drop_on_the_direct_route() {
    for dropped in [false, true] {
        let mut h = crate::scenario::Harness::new();
        let path = importer_with_expected_options(&mut h, json!({"size":2}));
        remember_importer(&mut h, true);
        let manifest_path = h.dir.join("plugins/sample/plugin.json");
        let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        let schema = &mut manifest["runtime"]["entries"][0]["input_schema"];
        schema["properties"]["label"] = json!({"type":"string","pattern":"^[a-z]+$"});
        assert!(crate::plugin_menu::form(schema).is_none(), "pattern is valid for an importer but unsupported by the form");
        std::fs::write(manifest_path, manifest.to_string()).unwrap();

        assert!(!crate::plugin_menu::offer_import(&mut h.app, &path), "an unsupported form must not claim the file");
        assert!(h.app.plugin_menu.dialogs.is_empty());
        assert!(h.app.file_load.idle());
        if dropped {
            h.app.drop_path(&path);
        } else {
            h.app.open_chosen_file(&path);
        }
        assert!(h.app.plugin_menu.dialogs.is_empty(), "no unsupported dialog can strand the open");
        let request = h.app.file_load.current_request().expect("the direct import was started");
        assert_eq!(request.path, path);
        assert!(!request.options.contains_key("options"), "the direct route retains its schema-default options");
    }
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn programmatic_imports_use_only_explicit_options_and_schema_defaults() {
    for command in ["doc.open", "file.import"] {
        for options in [json!({}), json!({"size":3}), json!({"size":null})] {
            let expected = if options == json!({}) { json!({"size":2}) } else { options.clone() };
            let mut h = crate::scenario::Harness::new();
            let path = importer_with_expected_options(&mut h, expected);
            remember_importer(&mut h, true);
            let memory = h.app.preferences.plugin_importer_options.clone();
            // Scripts execute these same engine commands. The guest traps on any other options.
            let run = h.app.run(command, json!({"path":path,"options":options}));
            if options == json!({"size":null}) {
                // An explicit null is the caller's own value; the schema refuses it, and no saved value replaces it.
                assert!(run.is_err_and(|error| error.contains("integer")));
            } else {
                run.unwrap();
            }
            assert!(h.app.plugin_menu.dialogs.is_empty());
            assert_eq!(h.app.preferences.plugin_importer_options, memory);
        }
        // MCP/control opens offload the exact supplied options, without showing a form.
        let mut h = crate::scenario::Harness::new();
        let path = importer_with_expected_options(&mut h, json!({"size":3}));
        remember_importer(&mut h, true);
        let (request, _reply) =
            solidcraft_control::ControlRequest::new("engine.execute", json!({"command":command,"params":{"path":path,"options":{"size":3}}}));
        assert!(crate::file_load::control(&mut h.app, request).is_none());
        assert!(h.app.plugin_menu.dialogs.is_empty());
        assert_eq!(h.app.file_load.current_request().unwrap().options["options"], json!({"size":3}));
        assert_eq!(h.app.preferences.plugin_importer_options["sample"]["convert"].values["size"], 7);
    }
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn removing_an_importer_forgets_every_entry_and_preferences_cancel_cannot_restore_it() {
    let mut h = crate::scenario::Harness::new();
    let path = importer_with_expected_options(&mut h, json!({"size":7}));
    remember_importer(&mut h, true);
    h.app
        .preferences
        .plugin_importer_options
        .get_mut("sample")
        .unwrap()
        .insert("second".into(), crate::plugin_menu::ImporterMemory::new(json!({"size":5}), true));
    h.app
        .preferences
        .plugin_importer_options
        .insert("other".into(), [("convert".into(), crate::plugin_menu::ImporterMemory::new(json!({"size":4}), true))].into());
    crate::prefs::control(&mut h.app, &json!({"open":"Plugins"})).unwrap();
    h.app.open_chosen_file(&path);
    h.app.run("plugin.remove", json!({"id":"sample"})).unwrap();
    assert!(!h.app.preferences.plugin_importer_options.contains_key("sample"));
    assert!(h.app.plugin_menu.dialogs.is_empty());
    crate::prefs::control(&mut h.app, &json!({"button":"cancel"})).unwrap();
    let mut restored = SolveApp::new(Session::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    assert!(!restored.preferences.plugin_importer_options.contains_key("sample"));
    assert_eq!(restored.preferences.plugin_importer_options["other"]["convert"].values["size"], 4);
}

/// A saved family whose active Short row is different from the Long row offered for insertion.
fn insert_design_configuration_source(path: &std::path::Path) -> (Session, u64) {
    let mut source = Session::default();
    for (command, params) in [
        ("parameters.add", json!({"name": "L", "expression": "25 mm"})),
        ("solid.box", json!({"length": "L", "width": 10, "height": 10})),
        ("config.configure", json!({"params": ["L"]})),
        ("config.row", json!({"name": "Default", "rename": "Short"})),
        ("config.row", json!({"name": "Long", "values": {"L": "30 mm"}})),
        ("config.activate", json!({"row": "Short"})),
        ("file.save", json!({"path": path})),
    ] {
        source.execute(command, &params).unwrap();
    }
    let long = source.doc.configs.rows.iter().find(|row| row.name == "Long").unwrap().id;
    (source, long)
}

#[test]
fn insert_design_configuration_picker_uses_the_chosen_row_or_the_saved_state() {
    for choice in [None, Some("Long"), Some("Saved state")] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        let path = h.dir.join("family.sc");
        let (source, long) = insert_design_configuration_source(&path);
        let short = source.doc.configs.active_row().unwrap().id;
        let saved = std::fs::read(&path).unwrap();
        let before = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();

        // The real Browse entry point, not a test-only setter or engine command.
        h.step(&json!({"choose_file": "family.sc"})).unwrap();
        h.app.start("component.insert_design");
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        let ask = h.app.insert_design_options.as_ref().expect("a saved family asks which row to insert");
        assert_eq!(ask.selected, 1, "the saved active row is selected by default");
        assert_eq!(ask.rows.rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["Short", "Long"]);
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before));
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(h.app.run("file.new", json!({})).is_err(), "the target design stays put while the question is open");
        let state = h.call("ui.inspect", json!({}));
        assert!(state["result"]["windows"].as_array().unwrap().iter().any(|window| window == "component.insert_design"));

        if let Some(choice) = choice {
            h.step(&json!({"click": {"handle": "insert_design:configuration"}})).unwrap();
            h.step(&json!({"widget": choice})).unwrap();
        }
        h.step(&json!({"click": {"handle": "insert_design:ok"}})).unwrap();
        h.settle();
        assert!(h.app.insert_design_options.is_none());
        let link = h.app.session.doc.links.values().next().expect("the selected design was inserted");
        let (configuration, volume) = match choice {
            Some("Saved state") => (None, 2500.0),
            Some("Long") => (Some(long), 3000.0),
            _ => (Some(short), 2500.0),
        };
        assert_eq!(link.configuration, configuration);
        let measured = h.app.session.execute("inspect.measure", &json!({})).unwrap();
        assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - volume).abs() < 1e-6);
        assert_eq!(h.app.session.undo.len(), undo + 1, "inserting is one undo step; choosing is none");
        assert_eq!(std::fs::read(&path).unwrap(), saved, "the source is never activated or saved by the picker");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.links.is_empty());
    }
}

#[test]
fn insert_design_configuration_picker_can_be_used_in_clean_view() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.language = "en".into();
    let (_, long) = insert_design_configuration_source(&h.dir.join("family.sc"));
    h.app.run("tab.window.clean", json!({"window": 0, "on": true})).unwrap();
    assert!(crate::view_windows::is_clean(&h.app));

    h.step(&json!({"choose_file": "family.sc"})).unwrap();
    h.app.start("component.insert_design");
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.insert_design_options.is_some());
    h.step(&json!({"click": {"handle": "insert_design:configuration"}})).unwrap();
    h.step(&json!({"widget": "Long"})).unwrap();
    h.step(&json!({"click": {"handle": "insert_design:ok"}})).unwrap();
    h.settle();
    let link = h.app.session.doc.links.values().next().expect("the selected design was inserted");
    assert_eq!(link.configuration, Some(long));
    assert!(crate::view_windows::is_clean(&h.app));

    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.step(&json!({"choose_file": "family.sc"})).unwrap();
    h.app.start("component.insert_design");
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.insert_design_options.is_some() && h.app.file_load_holds());
    h.step(&json!({"key": "Escape"})).unwrap();
    h.settle();
    assert!(h.app.insert_design_options.is_none() && !h.app.file_load_holds());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before));
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(crate::view_windows::is_clean(&h.app));

    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(!crate::view_windows::is_clean(&h.app), "Escape leaves clean view when no question is open");
}

#[test]
fn insert_design_configuration_cancel_and_escape_leave_the_design_and_source_unchanged() {
    for escape in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("family.solidcraft");
        insert_design_configuration_source(&path);
        let source = std::fs::read(&path).unwrap();
        let before = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        h.app.insert_design_async(&path.to_string_lossy(), None, &[]);
        h.settle();
        assert!(h.app.insert_design_options.is_some());
        if escape {
            h.step(&json!({"key": "Escape"})).unwrap();
        } else {
            h.step(&json!({"click": {"handle": "insert_design:cancel"}})).unwrap();
        }
        h.settle();
        assert!(h.app.insert_design_options.is_none() && h.app.file_load.idle());
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before));
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!(std::fs::read(&path).unwrap(), source);
    }
}

#[test]
fn insert_design_configuration_picker_keeps_the_saved_rows_of_an_unsaved_open_source() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let path = h.dir.join("family.sc");
    let (mut source, _) = insert_design_configuration_source(&path);
    source.execute("config.row", &json!({"name": "Unsaved", "values": {"L": "40 mm"}})).unwrap();
    crate::documents::open_tab(&mut h.app, source).unwrap();
    crate::documents::switch(&mut h.app, 0);
    h.app.start("component.insert_design");
    h.frames(3);
    let picked = h.call("ui.menuPick", json!({"item": "ui.insertOpenDesign"}));
    assert_eq!(picked["ok"], true, "{picked}");
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    let ask = h.app.insert_design_options.as_ref().expect("the open source also asks");
    assert_eq!(ask.rows.rows.len(), 2, "an unsaved row is not in the file being linked");
    h.step(&json!({"click": {"handle": "insert_design:ok"}})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.links.len(), 1);
    assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| !error && text.contains("unsaved changes")));
}

#[test]
fn insert_design_configuration_list_errors_do_not_fall_back_to_inserting() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let path = h.dir.join("bad.sc");
    std::fs::write(&path, "not a design").unwrap();
    let before = h.app.session.doc.clone();
    h.app.insert_design_async(&path.to_string_lossy(), None, &[]);
    h.settle();
    assert!(h.app.insert_design_options.is_none() && h.app.file_load.idle());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before));
    assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.contains("Could not read configurations")));
}

#[test]
fn insert_design_configuration_picker_refuses_a_row_replaced_after_it_was_offered() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let path = h.dir.join("family.sc");
    let (mut source, _) = insert_design_configuration_source(&path);
    source.execute("config.row", &json!({"name": "Victim", "values": {"L": "35 mm"}})).unwrap();
    let row = source.doc.configs.rows.iter().find(|row| row.name == "Victim").unwrap().id;
    source.execute("file.save", &json!({"path": path})).unwrap();
    let before = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.app.insert_design_async(&path.to_string_lossy(), None, &[]);
    h.settle();
    let ask = h.app.insert_design_options.as_mut().unwrap();
    ask.selected = ask.rows.rows.iter().position(|choice| choice.id == row).unwrap() + 1;
    let identity = ask.rows.row_identity(row);

    source.execute("edit.undo", &json!({})).unwrap();
    // SolidCraft never gives a row id twice (#28014): the counter set back, as in a file another
    // program wrote, gives the replacement the offered row's id.
    let mut design = (*source.doc).clone();
    design.next_id = row;
    source = Session::new(design);
    source.execute("config.row", &json!({"name": "Replacement", "values": {"L": "35 mm"}})).unwrap();
    assert_eq!(source.doc.configs.rows.iter().find(|choice| choice.name == "Replacement").unwrap().id, row);
    assert_ne!(source.doc.configs.row_identity(row), identity);
    source.execute("file.save", &json!({"path": path})).unwrap();
    h.step(&json!({"click": {"handle": "insert_design:ok"}})).unwrap();
    h.settle();
    assert!(h.app.insert_design_options.is_none() && h.app.file_load.idle());
    assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &before));
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.contains("was replaced")));
}

#[test]
fn insert_design_configuration_picker_preserves_user_row_names_in_a_translated_window() {
    for name in ["Open".to_string(), format!("{}Open", "Long configuration name ".repeat(5))] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "ja".into();
        h.call("ui.resize", json!({"width": 800, "height": 600}));
        let path = h.dir.join("family.sc");
        let (mut source, long) = insert_design_configuration_source(&path);
        source.execute("config.row", &json!({"name": long, "rename": name})).unwrap();
        source.execute("file.save", &json!({"path": path})).unwrap();
        h.app.insert_design_async(&path.to_string_lossy(), None, &[]);
        h.settle();
        h.step(&json!({"click": {"handle": "insert_design:configuration"}})).unwrap();
        // A name also used by a command stays literal; long names stay selectable in a small window.
        h.step(&json!({"widget": name})).unwrap();
        h.step(&json!({"click": {"handle": "insert_design:ok"}})).unwrap();
        h.settle();
        assert!(h.app.insert_design_options.is_none());
        assert_eq!(h.app.session.doc.links.values().next().unwrap().configuration, Some(long));
    }
}

#[test]
fn insert_design_configuration_programmatic_insertion_never_opens_the_picker() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let path = h.dir.join("family.sc");
    let (_, long) = insert_design_configuration_source(&path);
    let reply = h.call("engine.execute", json!({"command": "component.insert_design", "params": {"path": path, "configuration": long}}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(h.app.insert_design_options.is_none());
    assert_eq!(h.app.session.doc.links.values().next().unwrap().configuration, Some(long));
}

#[test]
fn insert_design_configuration_picker_skips_a_design_without_saved_rows() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let path = h.dir.join("ordinary.sc");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    source.execute("file.save", &json!({"path": path})).unwrap();
    assert!(source.doc.configs.rows.is_empty());
    h.app.insert_design_async(&path.to_string_lossy(), None, &[]);
    h.settle();
    assert!(h.app.insert_design_options.is_none() && h.app.file_load.idle());
    assert_eq!(h.app.session.doc.links.len(), 1, "a design without saved rows inserts directly");
}

#[test]
fn importer_folder_prompt_is_reserved_for_interactive_opens() {
    use crate::file_load::{Kind, Request};
    let interactive = Request::new("assembly.smp", Kind::Open);
    assert!(crate::file_load::interactive_import_prompt(&interactive));
    let mut programmatic = Request::new("assembly.smp", Kind::Open);
    programmatic.reply = Some(std::sync::mpsc::channel().0);
    assert!(!crate::file_load::interactive_import_prompt(&programmatic));
}

#[test]
fn opening_a_saved_link_cycle_in_the_background_warns_and_keeps_the_model() {
    let dir = scratch("open-link-cycle");
    let (a, b, c) = (dir.join("a.sc"), dir.join("b.sc"), dir.join("c.sc"));
    let mut part = solidcraft_engine_app::session();
    part.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
    part.execute("file.save", &json!({"path": b})).unwrap();
    let mut assembly = solidcraft_engine_app::session();
    assembly.execute("component.insert_design", &json!({"path": b})).unwrap();
    assembly.execute("file.save", &json!({"path": a})).unwrap();
    let mut outer = solidcraft_engine_app::session();
    outer.execute("component.insert_design", &json!({"path": a})).unwrap();
    outer.execute("file.save", &json!({"path": c})).unwrap();
    // Copy a saved design with a relative link to A into B, closing A → B → A on disk.
    std::fs::copy(&c, &b).unwrap();

    let mut desktop = Win::new();
    desktop.app.open_path_async(&a.to_string_lossy());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desktop.app.file_load.busy() || desktop.app.session.model.state().bodies.is_empty() {
        desktop.frame(vec![]);
        assert!(std::time::Instant::now() < deadline, "the open finishes");
        std::thread::yield_now();
    }
    assert_eq!(desktop.app.session.model.state().bodies.len(), 1);
    assert!(desktop.app.dialog.is_none());
    let (text, _, is_error) = desktop.app.status.as_ref().expect("opening the design warns about the cycle");
    let diagnostic = text.to_ascii_lowercase();
    assert!(!is_error && diagnostic.contains("cycl") && diagnostic.contains("a.sc") && diagnostic.contains("b.sc"), "{text}");
    // Reject the import-warning wrapper for every count: render it with a marker in place of
    // the count, then check its longest count-free wording is absent from this status.
    let marker = "\u{1}";
    let rendered = tr!("ui.import_warning_status", count = marker, warning = "").to_ascii_lowercase();
    let fixed = rendered.split(marker).filter(|s| !s.is_empty()).max_by_key(|s| s.len()).expect("a count-free phrase in the wrapper");
    assert!(!diagnostic.contains(fixed), "a design-open warning must be identified as such: {text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A mesh dropped on the window joins the design shown, even when that design is new and empty:
/// two meshes dropped at once leave one design holding both, not a tab each with only the last
/// one shown (#25908). A design file still opens as a document of its own.
#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn meshes_dropped_at_once_join_the_empty_design_instead_of_opening_tabs() {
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
    let dropped = |path: &std::path::Path| std::sync::Arc::new(Dropped(path.to_path_buf())) as egui::DroppedFileHandle;

    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let tetra = "solid t\nfacet normal 0 0 -1\n outer loop\n  vertex 0 0 0\n  vertex 0 10 0\n  vertex 10 0 0\n endloop\nendfacet\nfacet normal 0 -1 0\n outer loop\n  vertex 0 0 0\n  vertex 10 0 0\n  vertex 0 0 10\n endloop\nendfacet\nfacet normal -1 0 0\n outer loop\n  vertex 0 0 0\n  vertex 0 0 10\n  vertex 0 10 0\n endloop\nendfacet\nfacet normal 1 1 1\n outer loop\n  vertex 10 0 0\n  vertex 0 10 0\n  vertex 0 0 10\n endloop\nendfacet\nendsolid t\n";
    let first = h.dir.join("first.stl");
    let second = h.dir.join("second.stl");
    for path in [&first, &second] {
        std::fs::write(path, tetra).unwrap();
    }
    let tabs = h.app.docs.count();
    h.drop_files(egui::pos2(800.0, 500.0), vec![dropped(&first), dropped(&second)]);
    // An STL states no unit: the two files ask for theirs in the order they were dropped.
    for _ in 0..8 {
        if h.app.mesh_units.is_none() {
            break;
        }
        h.step(&json!({"click": {"handle": "mesh_units:ok"}})).unwrap();
        h.frames(2);
    }
    assert!(h.app.mesh_units.is_none(), "both files asked for their unit");
    h.settle();
    assert_eq!(h.app.docs.count(), tabs, "the drop opens no second design");
    let bodies: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies.len(), 2, "both meshes are bodies of the one design: {bodies:?}");

    let design = h.dir.join("plate.sc");
    let mut saved = solidcraft_engine_app::session();
    saved.execute("solid.box", &json!({"length": 40, "width": 30, "height": 2})).unwrap();
    saved.execute("file.save_as", &json!({"path": design})).unwrap();
    h.drop_files(egui::pos2(800.0, 500.0), vec![dropped(&design)]);
    h.settle();
    assert_eq!(h.app.docs.count(), tabs + 1, "a design file still opens as a document of its own");
}

/// The statuses of Open Linked Design that name the linked file show the file name as it is in
/// German: a file named like an engine sentence is not translated, while the reason is.
#[test]
fn german_open_linked_design_statuses_keep_a_stitch_diagnostic_file_name() {
    crate::i18n::install();
    let _language = solidcraft_ui_text::scope("de");
    let sentence = "Stitch result `A` remains open (boundary edges: 2).";
    let stitch = crate::i18n::tr_diagnostic(sentence);
    assert_ne!(stitch, sentence, "the sample is a known engine sentence");
    let mut app = SolveApp::new(Session::default(), Default::default());
    app.preferences.language = "de".into();
    let file = format!("{sentence}sc");
    let said = |app: &SolveApp| app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default();
    crate::network_prompt::open_linked(&mut app, &json!({"file": file, "found": false}));
    assert_eq!(said(&app), format!("Verknüpftes Design nicht gefunden: {file}"));
    assert!(!said(&app).contains(&stitch), "{}", said(&app));
    crate::network_prompt::open_linked(&mut app, &json!({"file": file, "found": null, "reason": "not allowed"}));
    assert_eq!(said(&app), format!("{file}: {}", crate::i18n::tr_diagnostic("not allowed")));
    assert!(!said(&app).contains(&stitch), "{}", said(&app));
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
fn insert_routing_uses_an_installed_importer() {
    let mut source = solidcraft_engine_app::session();
    source.execute("solid.box", &json!({"length": 1, "width": 2, "height": 3})).unwrap();
    let bytes = solidcraft_engine::io::write_design(&source.doc).unwrap();
    let (mut h, path) = importer_window("insert-routing", &bytes, "unused");
    let command = crate::file_load::insert_command(&path);
    assert_eq!(command, "file.insert_step");
    let result = h.app.session.execute(command, &json!({"path": path})).unwrap();
    let component = result["component"].as_u64().unwrap();
    assert_eq!(h.app.session.doc.links[&component].importer.as_ref().unwrap().format, "sample.convert");
}

#[test]
fn mcp_doc_open_new_tab_completes_when_tab_switches_or_ui_is_busy() {
    let dir = scratch("mcp-doc-open-new-tab");
    let path = large_design(&dir, 2);
    let mut w = Win::new();
    w.app.home.open = false;
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);

    w.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    crate::documents::open_tab_behind(&mut w.app, solidcraft_engine_app::session()).unwrap();
    crate::documents::switch(&mut w.app, 0);
    assert_eq!((w.app.docs.count(), w.app.docs.active), (2, 0));

    let (started, release) = hold_next(&mut w);
    let (open_req, open_reply) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": path, "new_tab": true}}));
    tx.send(open_req).unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        w.frame(vec![]);
        if started.try_recv().is_ok() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "MCP doc.open worker did not start");
        std::thread::yield_now();
    }

    // Switch away from the originating tab and start a sketch (making the UI non-quiet).
    crate::documents::switch(&mut w.app, 1);
    w.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert!(w.app.session.active_sketch.is_some());

    release.send(()).unwrap();
    let reply = loop {
        w.frame(vec![]);
        if let Ok(reply) = open_reply.try_recv() {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "MCP doc.open new_tab stalled instead of landing");
        std::thread::yield_now();
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(w.app.file_load.idle());
    assert_eq!(w.app.docs.count(), 3, "new_tab opened in its own tab behind the active sketch");
    assert!(w.app.session.active_sketch.is_some(), "active sketch on Tab 1 stayed open");
    w.app.finish_sketch();
    crate::documents::switch(&mut w.app, 2);
    assert!(w.app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &path)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn external_mcp_update_links_and_assistant_requests_serialize_in_fifo_order() {
    let dir = scratch("mcp-update-links-fifo");
    let part_path = large_design(&dir, 1);
    let mut w = Win::new();
    w.app.home.open = false;
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);

    w.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    w.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
    w.app.finish_sketch();
    w.app.run("component.insert_design", json!({"path": part_path})).unwrap();

    let (started, release) = hold_next(&mut w);
    let (update_req, update_reply) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "component.update_links", "params": {}}));
    tx.send(update_req).unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        w.frame(vec![]);
        if started.try_recv().is_ok() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "component.update_links worker did not start");
        std::thread::yield_now();
    }

    // Open an Extrude dialog (without mutating the session) so UpdateLinks enters `waiting` when its worker finishes.
    w.app.start("solid.extrude");
    w.frame(vec![]);
    assert!(w.app.dialog.is_some(), "Extrude dialog holds landing");

    // Enqueue interleaved Assistant and external MCP design mutations with known serial order.
    let turn = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (mut chat1, chat1_reply) = crate::control::ControlRequest::new(
        "engine.execute",
        json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "ChatBox1"}}),
    );
    chat1.chat_turn = Some(turn.clone());
    let (mcp2, mcp2_reply) = crate::control::ControlRequest::new(
        "engine.execute",
        json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new", "body_name": "McpBox2"}}),
    );
    let (mut chat3, chat3_reply) = crate::control::ControlRequest::new(
        "engine.execute",
        json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "ChatBox3"}}),
    );
    chat3.chat_turn = Some(turn.clone());
    assert!(chat1.serial < mcp2.serial && mcp2.serial < chat3.serial);

    w.app.chat_jobs.held.push_back(chat1);
    tx.send(mcp2).unwrap();
    w.app.chat_jobs.held.push_back(chat3);

    release.send(()).unwrap();
    frames_until(&mut w, "UpdateLinks finished worker and parked in waiting", |app| !app.file_load.busy() && !app.file_load.idle());
    for _ in 0..3 {
        w.frame(vec![]);
    }

    // Waiting UpdateLinks must hold its tab cleanly without discarding itself or letting held requests sneak past.
    assert!(update_reply.try_recv().is_err());
    assert!(chat1_reply.try_recv().is_err());
    assert!(mcp2_reply.try_recv().is_err());
    assert!(chat3_reply.try_recv().is_err());

    crate::dialogs::cancel(&mut w.app);
    let recv_with_frames = |w: &mut Win, rx: &std::sync::mpsc::Receiver<serde_json::Value>, label: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            w.frame(vec![]);
            if let Ok(v) = rx.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for {label}");
            std::thread::yield_now();
        }
    };

    let update_res = recv_with_frames(&mut w, &update_reply, "UpdateLinks");
    let chat1_res = recv_with_frames(&mut w, &chat1_reply, "ChatBox1");
    let mcp2_res = recv_with_frames(&mut w, &mcp2_reply, "McpBox2");
    let chat3_res = recv_with_frames(&mut w, &chat3_reply, "ChatBox3");

    assert_eq!(update_res["ok"], true, "UpdateLinks must not be discarded: {update_res}");
    assert_eq!(chat1_res["ok"], true, "{chat1_res}");
    assert_eq!(mcp2_res["ok"], true, "{mcp2_res}");
    assert_eq!(chat3_res["ok"], true, "{chat3_res}");
    assert!(w.app.file_load.idle());

    let ordered: Vec<&str> = w
        .app
        .session
        .doc
        .features
        .iter()
        .flat_map(|f| f.body_names.iter().map(String::as_str))
        .filter(|n| matches!(*n, "ChatBox1" | "McpBox2" | "ChatBox3"))
        .collect();
    assert_eq!(ordered, vec!["ChatBox1", "McpBox2", "ChatBox3"], "interleaved requests executed in FIFO serial order");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_only_inspection_requests_bypass_hold_while_file_load_waits() {
    let w = Win::new();
    let (inspect_exec, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "document.inspect", "params": {}}));
    let (inspect_direct, _) = crate::control::ControlRequest::new("document.inspect", json!({}));
    let (bodies_list, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "body.list", "params": {}}));
    let (comp_list, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "component.list", "params": {}}));
    let (doc_list, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "document.list", "params": {}}));
    let (measure_req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "inspect.measure", "params": {}}));
    let (joint_list, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "joint.list", "params": {}}));
    let (comp_links, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "component.links", "params": {}}));
    let (edges_req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "model.edges", "params": {"body": "Body1"}}));
    let (faces_req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "model.faces", "params": {"body": "Body1"}}));
    let (sketch_inspect, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "sketch.inspect", "params": {}}));
    let (joint_inspect, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "joint.inspect", "params": {}}));
    let (timeline_inspect, _) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "timeline.inspect", "params": {"feature": 1}}));
    let (params_list, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "parameters.list", "params": {}}));
    let (material_inspect, _) =
        crate::control::ControlRequest::new("engine.execute", json!({"command": "material.inspect", "params": {"material": "Steel"}}));
    let (browser_find, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "browser.find", "params": {"text": "plate"}}));
    let (body_features, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "model.body_features", "params": {}}));
    let (model_threads, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "model.threads", "params": {}}));
    let (mutate_box, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {}}));
    let (open_req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.open", "params": {"path": "a.sc"}}));
    let (plugin_cmd, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": "acme.gear", "params": {}}));

    assert!(crate::control_job::is_read_only_request(&inspect_exec));
    assert!(crate::control_job::is_read_only_request(&inspect_direct));
    assert!(crate::control_job::is_read_only_request(&bodies_list));
    assert!(crate::control_job::is_read_only_request(&comp_list));
    assert!(crate::control_job::is_read_only_request(&doc_list));
    assert!(crate::control_job::is_read_only_request(&measure_req));
    assert!(crate::control_job::is_read_only_request(&joint_list));
    assert!(crate::control_job::is_read_only_request(&comp_links));
    assert!(crate::control_job::is_read_only_request(&edges_req));
    assert!(crate::control_job::is_read_only_request(&faces_req));
    assert!(crate::control_job::is_read_only_request(&sketch_inspect));
    assert!(crate::control_job::is_read_only_request(&joint_inspect));
    for req in [&timeline_inspect, &params_list, &material_inspect, &browser_find, &body_features, &model_threads] {
        assert!(crate::control_job::is_read_only_request(req));
        assert!(crate::control_job::reads_design_contents(req));
        assert!(!w.app.request_must_hold(req, true, false));
    }
    // Commands that mutate session or viewport state stay classified as non-read-only.
    for cmd in ["inspect.interference", "inspect.thickness", "inspect.draft", "inspect.curvature_comb", "inspect.curvature_map"] {
        let (req, _) = crate::control::ControlRequest::new("engine.execute", json!({"command": cmd, "params": {}}));
        assert!(!crate::control_job::is_read_only_request(&req), "{cmd}");
    }
    assert!(!crate::control_job::is_read_only_request(&mutate_box));
    assert!(!crate::control_job::is_read_only_request(&open_req));
    // A plugin command may change the design: it waits for the load like any change.
    assert!(!crate::control_job::is_read_only_request(&plugin_cmd));
    assert!(w.app.request_must_hold(&plugin_cmd, true, false));

    assert!(!w.app.request_must_hold(&inspect_exec, true, false));
    assert!(!w.app.request_must_hold(&bodies_list, true, false));
    assert!(!w.app.request_must_hold(&comp_list, true, false));
    assert!(!w.app.request_must_hold(&measure_req, true, false));
    assert!(!w.app.request_must_hold(&joint_list, true, false));
    assert!(!w.app.request_must_hold(&comp_links, true, false));
    assert!(w.app.request_must_hold(&mutate_box, true, false));
    assert!(w.app.request_must_hold(&open_req, true, false));
}

/// A watcher of frames that do not end (#29140) writing its lines to a channel: written down
/// once a frame has run `stuck_ms`, looking every `look_ms`.
fn stuck_watcher(stuck_ms: u64, look_ms: u64) -> (crate::frame_watch::Watcher, std::sync::mpsc::Receiver<crate::frame_watch::Line>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let watcher = crate::frame_watch::Watcher::start(
        stuck_ms,
        look_ms,
        Box::new(move |line| {
            let _ = tx.send(line);
        }),
    )
    .unwrap();
    (watcher, rx)
}

/// A frame held in one place is written down once while it is held, naming the agent request it
/// runs and the step it is in, or the last step that ended; the frame's end adds its own line.
/// The window thread here is held until the line comes: no time is guessed.
#[test]
fn a_frame_that_does_not_end_is_written_down_once_naming_where_it_is() {
    use crate::frame_watch::{self, Line};
    let wait = std::time::Duration::from_secs(120);
    let mut w = Win::new();
    let (watcher, lines) = stuck_watcher(20, 1);
    w.app.frame_watch.watcher = Some(watcher);
    // An agent's request in the frame's control jobs.
    frame_watch::begin(&mut w.app);
    frame_watch::step(&mut w.app, "background ticks");
    frame_watch::enters(&mut w.app, "control jobs");
    let (req, _reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "solid.fillet", "params": {}}));
    let was = frame_watch::request_begins(&w.app, &req);
    let Ok(Line::Stuck { what, ms }) = lines.recv_timeout(wait) else { panic!("the held frame is written down while it is held") };
    assert_eq!(what, "running engine.execute solid.fillet (in the step \"control jobs\", idle)");
    assert!(ms >= 20, "{ms}");
    frame_watch::request_ends(&w.app, was);
    frame_watch::step(&mut w.app, "control jobs");
    frame_watch::end(&mut w.app);
    assert!(matches!(lines.try_recv(), Ok(Line::Ended { ms, .. }) if ms >= 20), "its end follows its line");
    // No request: the last step that ended.
    frame_watch::begin(&mut w.app);
    frame_watch::step(&mut w.app, "model scene");
    let Ok(Line::Stuck { what, .. }) = lines.recv_timeout(wait) else { panic!("the held frame is written down while it is held") };
    assert_eq!(what, "after the step \"model scene\" (idle)");
    frame_watch::end(&mut w.app);
    assert!(matches!(lines.try_recv(), Ok(Line::Ended { .. })));
    // Stopped and joined: every line it would ever write is in, one per held frame.
    w.app.frame_watch.watcher = None;
    assert_eq!(lines.try_iter().count(), 0, "one line per held frame");
}

thread_local! {
    /// This test thread's log lines, once it asked for them ([`logged`]).
    static LOGGED: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// The test binary's logger: it keeps the lines of the threads that asked for them.
struct ThreadLog;

impl log::Log for ThreadLog {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let _ = LOGGED.try_with(|lines| {
            if let Some(lines) = lines.borrow_mut().as_mut() {
                lines.push(record.args().to_string());
            }
        });
    }

    fn flush(&self) {}
}

/// The lines this thread logged since its last call; the first call starts keeping them.
fn logged() -> Vec<String> {
    static LOGGER: ThreadLog = ThreadLog;
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        if log::set_logger(&LOGGER).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
    });
    LOGGED.with(|lines| lines.borrow_mut().replace(Vec::new()).unwrap_or_default())
}

/// An agent's request for a design behind the shown one runs on the window thread too: a frame
/// stuck in it names it and that it runs on a background tab, as the shown tab's requests are
/// named, and each command it runs there is a line of the log, as the shown tab's are. Here a
/// read (run at once) and a change (from the tab's queue) each wait for that design's checks,
/// held until the frame's line comes: no time is guessed.
#[test]
fn a_frame_stuck_in_a_background_tab_request_names_it() {
    use crate::frame_watch::{self, Line};
    let wait = std::time::Duration::from_secs(120);
    let mut w = Win::new();
    w.app.home.open = false;
    let mut behind = Session::default();
    behind.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let document = behind.document_id.clone();
    crate::documents::open_tab(&mut w.app, behind).unwrap();
    crate::documents::switch(&mut w.app, 0);
    w.frame(vec![]);
    let tab = w.app.docs.slot(1).expect("the design behind").tab;
    assert_ne!(w.app.session.document_id, document, "the design is behind the shown one");
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (watcher, mut lines) = stuck_watcher(500, 1);
    w.app.frame_watch.watcher = Some(watcher);
    let _ = logged();
    let read = json!({"command": "document.inspect", "params": {}, "document": document});
    let change = json!({"command": "solid.box", "params": {"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}, "document": document});
    for (params, command) in [(read, "document.inspect"), (change, "solid.box")] {
        let slot = w.app.docs.slot_for_tab_mut(tab).unwrap();
        let end = slot.session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let (req, reply) = crate::control::ControlRequest::new("engine.execute", params);
        tx.send(req).unwrap();
        // The checks end once the frame's line is written, or after the wait.
        let (line, back) = std::thread::scope(|s| {
            let watched = s.spawn(move || {
                let line = lines.recv_timeout(wait);
                end();
                (line, lines)
            });
            frame_watch::begin(&mut w.app);
            frame_watch::step(&mut w.app, "background ticks");
            frame_watch::enters(&mut w.app, "control jobs");
            w.app.drain_control(&w.ctx);
            frame_watch::step(&mut w.app, "control jobs");
            frame_watch::end(&mut w.app);
            watched.join().unwrap()
        });
        lines = back;
        let Ok(Line::Stuck { what, .. }) = line else { panic!("the held frame is written down while it is held: {line:?}") };
        let named = format!("running engine.execute {command} on a background tab (in the step \"control jobs\", ");
        assert!(what.starts_with(&named), "{what}");
        assert!(matches!(lines.try_recv(), Ok(Line::Ended { .. })), "its end follows its line");
        let got = reply.try_recv().expect("answered in that frame");
        assert_eq!(got["ok"], true, "{got}");
        let log = logged();
        assert!(log.contains(&format!("command {command} on a background tab")), "{log:?}");
    }
    assert_eq!(w.app.docs.slot_for_tab_mut(tab).unwrap().session.doc.features.len(), 2, "the change went to the design behind");
    assert_eq!(w.app.session.doc.features.len(), 0, "the shown design is untouched");
    w.app.frame_watch.watcher = None;
    assert_eq!(lines.try_iter().count(), 0, "one line per held frame");
}

/// In the desktop app, an agent's change for a design behind the shown one is computed beside
/// the window, then applied on the window thread by a later frame: a frame stuck applying it
/// names it too, as `run_control` names the shown tab's. Here that design's checks are held
/// until a frame's line comes: the frames before the change is computed end at once, and the
/// one that applies it is kept there, whenever the change is ready.
#[test]
fn a_frame_stuck_applying_a_background_tab_change_names_it() {
    use crate::frame_watch::{self, Line};
    let wait = std::time::Duration::from_secs(120);
    let mut w = Win::new();
    w.app.home.open = false;
    w.app.apply_off_thread = Some(std::time::Duration::ZERO);
    w.app.preferences.agent_off_thread = true;
    let mut behind = Session::default();
    behind.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let document = behind.document_id.clone();
    crate::documents::open_tab(&mut w.app, behind).unwrap();
    crate::documents::switch(&mut w.app, 0);
    w.frame(vec![]);
    let tab = w.app.docs.slot(1).expect("the design behind").tab;
    w.app.docs.slot_for_tab_mut(tab).unwrap().session.settle_feature_checks(true);
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let change = json!({"command": "solid.box", "params": {"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}, "document": document});
    let (req, reply) = crate::control::ControlRequest::new("engine.execute", change);
    tx.send(req).unwrap();
    w.app.drain_control(&w.ctx);
    assert!(reply.try_recv().is_err(), "the change is computed beside the window");
    assert!(w.app.docs.slot_for_tab_mut(tab).unwrap().jobs.chat_jobs.job.is_some(), "the change is computed beside the window");
    let end = w.app.docs.slot_for_tab_mut(tab).unwrap().session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
    let (watcher, lines) = stuck_watcher(500, 1);
    w.app.frame_watch.watcher = Some(watcher);
    // The checks end once a frame's line is written, or after the wait.
    let (line, lines, got) = std::thread::scope(|s| {
        let watched = s.spawn(move || {
            let line = lines.recv_timeout(wait);
            end();
            (line, lines)
        });
        let deadline = std::time::Instant::now() + wait;
        let got = loop {
            frame_watch::begin(&mut w.app);
            frame_watch::step(&mut w.app, "background ticks");
            frame_watch::enters(&mut w.app, "control jobs");
            w.app.poll_control_jobs(&w.ctx);
            frame_watch::step(&mut w.app, "control jobs");
            frame_watch::end(&mut w.app);
            if let Ok(got) = reply.try_recv() {
                break Some(got);
            }
            if std::time::Instant::now() > deadline {
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let (line, lines) = watched.join().unwrap();
        (line, lines, got)
    });
    let Ok(Line::Stuck { what, .. }) = line else { panic!("the frame that applies the change is written down while it is held: {line:?}") };
    assert!(what.starts_with("running engine.execute solid.box on a background tab (in the step \"control jobs\", "), "{what}");
    assert!(matches!(lines.try_recv(), Ok(Line::Ended { .. })), "its end follows its line");
    let got = got.expect("the change is applied");
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(w.app.docs.slot_for_tab_mut(tab).unwrap().session.doc.features.len(), 2, "the change went to the design behind");
    assert_eq!(w.app.session.doc.features.len(), 0, "the shown design is untouched");
    w.app.frame_watch.watcher = None;
    assert_eq!(lines.try_iter().count(), 0, "one line per held frame");
}

/// A frame that ends writes nothing, with an agent's request in it or not, and nothing runs
/// between frames however long the window waits, after a drawn frame or a logic-only pass. The
/// window's frames go through the steps the watcher names, the agent's requests in their own.
#[test]
fn a_frame_that_ends_writes_nothing() {
    use crate::frame_watch::{self, STUCK_MS};
    let mut w = Win::new();
    // Looks only when this test asks it to.
    let (watcher, lines) = stuck_watcher(STUCK_MS, 3_600_000);
    let live = std::sync::Arc::clone(&watcher.live);
    w.app.frame_watch.watcher = Some(watcher);
    // Just under the time, a frame in progress is not written down.
    frame_watch::begin(&mut w.app);
    let began = live.began().unwrap();
    assert!(!live.look(began + STUCK_MS - 1, 0));
    frame_watch::end(&mut w.app);
    assert_eq!(live.began(), None);
    assert!(!live.look(began + 100 * STUCK_MS, 0), "between frames");
    // The window's frames answering an agent's request.
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_rx = Some(rx);
    let (req, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "document.inspect", "params": {}}));
    tx.send(req).unwrap();
    w.app.home.open = false;
    let mut answered = false;
    for _ in 0..2000 {
        w.frame(vec![]);
        assert_eq!(live.began(), None, "every drawn frame ends");
        assert!(!live.look(live.ms() + 100 * STUCK_MS, 0), "between frames");
        let names: Vec<&str> = w.app.frame_watch.steps().iter().map(|(n, _)| *n).collect();
        let at = |n: &str| names.iter().position(|m| *m == n);
        let order = (at("background ticks"), at("control jobs"), at("viewport before the model"));
        assert!(matches!(order, (Some(a), Some(b), Some(c)) if a < b && b < c), "{names:?}");
        if reply.try_recv().is_ok() {
            answered = true;
            break;
        }
    }
    assert!(answered, "the request is answered");
    // A pass of the logic alone, between drawn frames, does not leave its frame running.
    let _ = w.ctx.run_logic(&RawInput::default(), |ctx| w.app.logic(ctx));
    assert_eq!(live.began(), None, "a logic-only pass ends its frame");
    assert!(!live.look(live.ms() + 100 * STUCK_MS, 0));
    w.app.frame_watch.watcher = None;
    assert_eq!(lines.try_iter().count(), 0, "nothing written");
}

/// The watcher stops at once when the window closes, without waiting for its next look: the
/// close drops it, which wakes and joins its thread.
#[test]
fn the_frame_watcher_stops_when_the_window_closes() {
    let mut w = Win::new();
    let (watcher, lines) = stuck_watcher(crate::frame_watch::STUCK_MS, 3_600_000);
    let live = std::sync::Arc::clone(&watcher.live);
    w.app.frame_watch.watcher = Some(watcher);
    w.frame(vec![]);
    assert_eq!(std::sync::Arc::strong_count(&live), 3, "the app, its thread and this test");
    drop(w);
    assert_eq!(std::sync::Arc::strong_count(&live), 1, "its thread ended with the app");
    assert_eq!(lines.try_iter().count(), 0);
}

/// A frame written down names, when it ends, how long each of its steps took (#32464): its line
/// was written at the third second, from where it was then, and the rest of the frame may have
/// gone elsewhere. Only the steps of `STEP_MS` or more are listed. The test moves the window's
/// clock on instead of waiting, and looks at the frame itself.
#[test]
fn a_frame_written_down_lists_its_steps_when_it_ends() {
    use crate::frame_watch::{self, Line, STEP_MS, STUCK_MS};
    let mut w = Win::new();
    // Looks only when this test asks it to.
    let (watcher, lines) = stuck_watcher(STUCK_MS, 3_600_000);
    let live = std::sync::Arc::clone(&watcher.live);
    w.app.frame_watch.watcher = Some(watcher);
    frame_watch::begin(&mut w.app);
    frame_watch::step(&mut w.app, "background ticks");
    frame_watch::enters(&mut w.app, "control jobs");
    crate::test_support::skip_wall_clock(5_000.0);
    assert!(live.look(live.began().unwrap() + STUCK_MS, 0));
    let Ok(Line::Stuck { what, .. }) = lines.try_recv() else { panic!("the frame is written down") };
    assert_eq!(what, "in the step \"control jobs\" (idle)");
    frame_watch::step(&mut w.app, "control jobs");
    // Most of the frame goes by in a later step.
    crate::test_support::skip_wall_clock(65_000.0);
    frame_watch::step(&mut w.app, "display refinement");
    frame_watch::end(&mut w.app);
    let Ok(Line::Ended { steps, .. }) = lines.try_recv() else { panic!("its end follows its line") };
    let at = |name: &str| steps.iter().position(|(n, _)| *n == name);
    let (Some(control), Some(refinement)) = (at("control jobs"), at("display refinement")) else { panic!("{steps:?}") };
    assert!(control < refinement, "{steps:?}");
    assert!(steps[control].1 >= 5_000 && steps[refinement].1 >= 65_000, "{steps:?}");
    assert!(steps.iter().all(|(_, ms)| *ms as f64 >= STEP_MS), "only the long steps: {steps:?}");
    w.app.frame_watch.watcher = None;
    assert_eq!(lines.try_iter().count(), 0);
    // How the app's log writes it.
    let ended = Line::Ended { ms: 70151, steps: vec![("control jobs", 5120), ("display refinement", 64900)] };
    assert_eq!(ended.text(), "that frame ended after 70151 ms: control jobs 5120 ms, display refinement 64900 ms");
    assert_eq!(Line::Ended { ms: 3500, steps: Vec::new() }.text(), "that frame ended after 3500 ms");
}

/// A frame written down that goes on is written down again once it is somewhere else, at most
/// once every `RETELL_MS` (#32464): a frame that never ends is placed where it last was, in the
/// app's log and the crash journal. One that stays in one place writes nothing more. The test
/// looks at the frame itself, at the times it names.
#[test]
fn a_frame_written_down_is_written_down_again_where_it_goes() {
    use crate::frame_watch::{self, Line, RETELL_MS, STUCK_MS};
    let mut w = Win::new();
    // Looks only when this test asks it to.
    let (watcher, lines) = stuck_watcher(STUCK_MS, 3_600_000);
    let live = std::sync::Arc::clone(&watcher.live);
    w.app.frame_watch.watcher = Some(watcher);
    frame_watch::begin(&mut w.app);
    frame_watch::enters(&mut w.app, "control jobs");
    let (req, _reply) = crate::control::ControlRequest::new("engine.batch", json!({"steps": []}));
    let was = frame_watch::request_begins(&w.app, &req);
    let began = live.began().unwrap();
    let told = began + STUCK_MS;
    assert!(live.look(told, 0));
    assert!(matches!(lines.try_recv(), Ok(Line::Stuck { what, .. }) if what == "running engine.batch (in the step \"control jobs\", idle)"));
    // Still in the same place: nothing more.
    assert!(!live.look(told + RETELL_MS, 0));
    // The request is over and the frame is in a later step.
    frame_watch::request_ends(&w.app, was);
    frame_watch::step(&mut w.app, "control jobs");
    frame_watch::step(&mut w.app, "display refinement");
    assert!(live.look(told + RETELL_MS, 0));
    let Ok(Line::Stuck { what, ms }) = lines.try_recv() else { panic!("written down again") };
    assert_eq!(what, "after the step \"display refinement\" (idle)");
    assert_eq!(ms, STUCK_MS + RETELL_MS);
    // Somewhere else again: not before `RETELL_MS` after that line.
    frame_watch::step(&mut w.app, "model scene");
    assert!(!live.look(told + 2 * RETELL_MS - 1, 0));
    assert!(live.look(told + 2 * RETELL_MS, 0));
    assert!(matches!(lines.try_recv(), Ok(Line::Stuck { what, .. }) if what == "after the step \"model scene\" (idle)"));
    frame_watch::end(&mut w.app);
    assert!(matches!(lines.try_recv(), Ok(Line::Ended { .. })));
    // The next frame starts afresh: written down once it has run the time, not before.
    frame_watch::begin(&mut w.app);
    frame_watch::step(&mut w.app, "model scene");
    let began = live.began().unwrap();
    assert!(!live.look(began + STUCK_MS - 1, 0));
    assert!(live.look(began + STUCK_MS, 0));
    assert!(matches!(lines.try_recv(), Ok(Line::Stuck { what, .. }) if what == "after the step \"model scene\" (idle)"));
    frame_watch::end(&mut w.app);
    w.app.frame_watch.watcher = None;
    assert_eq!(lines.try_iter().count(), 1, "the second frame's end");
}

/// The window's frame runs from the start of its logic to the end of its UI (#32464): the work
/// before the logic's ticks and after the panels are steps of the frame, so a frame stuck there is
/// written down too.
#[test]
fn a_window_frame_runs_from_its_logic_to_the_end_of_its_ui() {
    let mut w = Win::new();
    for _ in 0..3 {
        w.frame(vec![]);
        let names: Vec<&str> = w.app.frame_watch.steps().iter().map(|(n, _)| *n).collect();
        assert_eq!(names.first(), Some(&"before the ticks"), "{names:?}");
        assert!(names.ends_with(&["the rest of the frame", "after the UI"]), "{names:?}");
        assert!(names.contains(&"control jobs"), "{names:?}");
    }
}

/// What ran after the viewport's scene is named in the frame's steps, so a slow frame says whether
/// it was the view's overlays, the panels or the rest: with a design open (not the start page),
/// the panels end before the rest of the frame, and the view's overlays before the panels. What
/// ran before the model is named too (the UI pass before the workspace, the view's pick followed,
/// the panels' layout, the view's world, its hover pick and its joint glyphs).
#[test]
fn a_frame_names_the_view_overlays_and_the_panels() {
    let mut w = Win::new();
    w.app.home.open = false;
    w.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    for _ in 0..3 {
        w.frame(vec![]);
    }
    let names: Vec<&str> = w.app.frame_watch.steps().iter().map(|(n, _)| *n).collect();
    let at = |name: &str| names.iter().position(|n| *n == name);
    let (Some(panels), Some(rest)) = (at("panels"), at("the rest of the frame")) else { panic!("{names:?}") };
    assert!(panels < rest, "{names:?}");
    if let Some(overlays) = at("viewport overlays") {
        assert!(overlays < panels, "{names:?}");
    }
    // Before the viewport's model: the UI pass before the workspace, the timeline following the
    // view's pick, the panels' layout, then in the view the world it shows, the pick under the
    // pointer and the joint glyphs, in that order, so a frame held before the model says which
    // of them held it.
    let before = ["before the workspace", "view pick", "panel layout", "world placed", "hover pick", "joint glyphs", "viewport before the model"];
    let order: Vec<Option<usize>> = before.iter().map(|n| at(n)).collect();
    assert!(order.iter().all(Option::is_some), "{names:?}");
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
}

/// Measurement (#29140), run with `--include-ignored`: a frame held past the time is written down
/// while it is held, by the app's own watcher times; a frame that ends pays the watcher's
/// bookkeeping only. Alternates frames without and with a watcher, so both sides see the same
/// machine.
#[test]
#[ignore = "measurement"]
fn measure_the_frame_watcher() {
    use crate::frame_watch::{self, LOOK_MS, Line, STUCK_MS};
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut w = Win::new();
    // A held frame, at the app's own times: when its line comes.
    let (watcher, lines) = stuck_watcher(STUCK_MS, LOOK_MS);
    w.app.frame_watch.watcher = Some(watcher);
    let t = std::time::Instant::now();
    frame_watch::begin(&mut w.app);
    frame_watch::step(&mut w.app, "background ticks");
    frame_watch::enters(&mut w.app, "control jobs");
    let Ok(Line::Stuck { what, ms }) = lines.recv_timeout(std::time::Duration::from_secs(60)) else { panic!("written down") };
    println!("MEASURE held_frame line_after_ms={:.0} reported_ms={ms} what={what:?}", t.elapsed().as_secs_f64() * 1000.0);
    frame_watch::end(&mut w.app);
    w.app.frame_watch.watcher = None;
    // The bookkeeping of a frame: begin, eight steps, end.
    let bookkeeping = |w: &mut Win| {
        let n = 200_000;
        let t = std::time::Instant::now();
        for _ in 0..n {
            frame_watch::begin(&mut w.app);
            for name in
                ["background ticks", "control jobs", "viewport before the model", "display refinement", "model scene", "highlight scene", "a", "b"]
            {
                frame_watch::step(&mut w.app, name);
            }
            frame_watch::end(&mut w.app);
        }
        t.elapsed().as_secs_f64() * 1e9 / n as f64
    };
    // Whole frames of the window with a design.
    w.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let frames = |w: &mut Win| {
        let n = 200;
        let t = std::time::Instant::now();
        for _ in 0..n {
            w.frame(vec![]);
        }
        t.elapsed().as_secs_f64() * 1e6 / n as f64
    };
    let (mut book, mut frame) = ([Vec::new(), Vec::new()], [Vec::new(), Vec::new()]);
    let mut written = 0;
    for round in 0..10 {
        for with in [round % 2 == 1, round % 2 == 0] {
            let (watcher, lines) = stuck_watcher(STUCK_MS, LOOK_MS);
            w.app.frame_watch.watcher = with.then_some(watcher);
            book[usize::from(with)].push(bookkeeping(&mut w));
            frame[usize::from(with)].push(frames(&mut w));
            w.app.frame_watch.watcher = None;
            written += lines.try_iter().count();
        }
    }
    let [book_off, book_on] = book.map(median);
    let [frame_off, frame_on] = frame.map(median);
    println!("MEASURE bookkeeping_ns_per_frame without={book_off:.0} with={book_on:.0}");
    println!("MEASURE window_frame_us without={frame_off:.0} with={frame_on:.0}");
    println!("MEASURE lines_written_by_ending_frames={written}");
}

/// Each file kind opens at its own starting point (owner, 2026-12-10), the extension alone
/// deciding: a `.scasm` in Assemble mode, a `.scprt` in modelling on the MODEL tab, a `.scdwg` on
/// its drawing's sheet, and a `.sc` as before. Nothing is locked by kind: Finish Assemble leaves
/// the mode and the assembly takes geometry commands like any design.
#[test]
fn each_file_kind_opens_at_its_own_starting_point() {
    let dir = scratch("file-kind-start");
    let save = |name: &str| {
        let path = dir.join(name).to_string_lossy().into_owned();
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        if name.ends_with(".scprt") {
            s.execute("drawing.create", &json!({})).unwrap();
            s.execute("drawing.save_file", &json!({"path": dir.join("plate.scdwg").to_string_lossy()})).unwrap();
            s.execute("file.save", &json!({})).unwrap();
        }
        path
    };
    let (plain, part, assembly) = (save("plain.sc"), save("plate.scprt"), save("frame.SCASM"));
    let drawing = dir.join("plate.scdwg").to_string_lossy().into_owned();
    let open = |path: &str| {
        let mut w = Win::new();
        w.app.home.open = false;
        // Left on another tab, as the design before it may leave the ribbon.
        w.app.ui.tab = "INSPECT".into();
        w.app.open_path_async(path);
        frames_until(&mut w, "the open finishes", |app| !app.file_load.busy());
        for _ in 0..3 {
            w.frame(vec![]);
        }
        w
    };

    let w = open(&plain);
    assert!(!w.app.session.assembling() && !crate::drawing_workspace::active(&w.app), "a .sc starts as before");
    assert_eq!(w.app.ui.tab, "INSPECT", "a .sc keeps the tab it found");

    let w = open(&part);
    assert!(!w.app.session.assembling() && !crate::drawing_workspace::active(&w.app));
    assert_eq!(w.app.ui.tab, "MODEL", "a part starts modelling");

    let mut w = open(&assembly);
    assert!(w.app.session.assembling(), "an assembly starts in Assemble mode, whatever the extension's case");
    assert_eq!(w.app.ui.tab, crate::workspace::ASSEMBLE_MODE_TAB);
    w.app.run("assemble.finish", json!({})).unwrap();
    for _ in 0..2 {
        w.frame(vec![]);
    }
    assert_eq!(w.app.ui.tab, "ASSEMBLE", "Finish goes back to the ASSEMBLE tab");
    w.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2})).expect("nothing is locked by kind");

    let w = open(&drawing);
    assert!(crate::drawing_workspace::active(&w.app) && w.app.session.open_drawing.is_some(), "a drawing file starts on its sheet");
    assert!(!w.app.session.assembling());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Switching back to a desktop tab whose bodies are still cold (for example, because opening a
/// second tab interrupted its initial open meshing) resumes background meshing without resetting
/// the saved camera or exposing cold bodies to synchronous UI-thread tessellation (#33128).
#[test]
fn returning_to_a_tab_with_cold_bodies_resumes_open_meshing_without_resetting_camera() {
    let ctx = crate::fonts::test_context();
    let mut s1 = solidcraft_engine_app::session();
    s1.execute("solid.cylinder", &json!({"base": [0, 0, 0], "radius": 10, "height": 20})).unwrap();
    s1.execute("solid.cylinder", &json!({"base": [40, 0, 0], "radius": 10, "height": 20, "operation": "new"})).unwrap();
    let world1 = crate::open_meshing::session_world(&s1);
    assert_eq!(world1.bodies.len(), 2);
    // Simulate a tab whose open meshing was interrupted partway: one body ready, one still cold.
    let _ = world1.bodies[0].mesh_in_place();
    assert!(world1.bodies[0].reference_ready());
    assert!(!world1.bodies[1].reference_ready());

    let mut app = SolveApp::new(s1, Default::default());
    app.cam.yaw += 0.7;
    app.cam.pitch -= 0.2;
    let saved_cam = app.cam;

    let mut s2 = solidcraft_engine_app::session();
    s2.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    crate::documents::open_tab(&mut app, s2).unwrap();
    crate::open_meshing::without_threads(|| {
        crate::open_meshing::start(&mut app, None);
        crate::open_meshing::refresh(&mut app, 1e6);
        crate::open_meshing::tick(&mut app, &ctx);
    });
    assert!(!crate::open_meshing::active(&app), "the second tab finished meshing");

    // Returning to the first tab must resume background meshing for its cold body without reframing.
    crate::documents::switch(&mut app, 0);
    let (_, w) = solidcraft_engine::kernel::profile::capture(|| crate::viewport::model_bounds(&app));
    assert_eq!(w.tessellate_ms, 0.0, "model_bounds after tab switch must not tessellate cold bodies on the window thread");
    assert!(crate::open_meshing::active(&app), "returning to a tab with cold bodies resumes open_meshing");
    let shown = crate::open_meshing::shown_world(&app);
    assert_eq!(shown.bodies.len(), 1, "only already-ready bodies are shown before background meshing finishes");
    assert_eq!(shown.bodies[0].name, world1.bodies[0].name);
    assert!(shown.bodies.iter().all(|b| b.reference_ready()));
    assert_eq!(app.cam, saved_cam, "switching back keeps the tab's saved camera");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut now = 2e6;
    while crate::open_meshing::active(&app) {
        assert!(std::time::Instant::now() < deadline, "resumed open_meshing finished");
        now += 1.0;
        crate::open_meshing::refresh(&mut app, now);
        crate::open_meshing::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(world1.bodies.iter().all(|b| b.reference_ready()), "all bodies are now warmed");
    assert_eq!(crate::open_meshing::shown_world(&app).bodies.len(), 2);
    assert_eq!(app.cam, saved_cam, "finishing resumed meshing does not refit or reset the saved camera");
}

/// Update Links installs a fresh evaluated model with cold linked bodies: desktop must start
/// background open meshing for them while preserving the user's camera (#33128).
#[test]
fn update_links_starts_open_meshing_for_cold_bodies_without_resetting_camera() {
    let dir = scratch("update-links-open-meshing");
    let part = dir.join("plate.solidcraft");
    let case = dir.join("case.solidcraft");
    let save_part = |height: f64| {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": height})).unwrap();
        s.execute("file.save", &json!({"path": part, "cache": false})).unwrap();
    };
    save_part(5.0);

    let ctx = crate::fonts::test_context();
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
    app.home.open = false;
    app.run("component.insert_design", json!({"path": part})).unwrap();
    app.run("file.save", json!({"path": case})).unwrap();
    for b in &crate::open_meshing::session_world(&app.session).bodies {
        let _ = b.mesh_in_place();
    }
    app.open_meshing = None;
    app.cam.yaw += 0.6;
    app.cam.pitch -= 0.15;
    let saved_cam = app.cam;

    save_part(15.0);
    app.start("component.update_links");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !app.file_load.idle() {
        assert!(std::time::Instant::now() < deadline, "Update Links finished");
        crate::file_load::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    assert!(crate::open_meshing::active(&app), "Update Links with cold bodies starts open_meshing");
    let (_, w) = solidcraft_engine::kernel::profile::capture(|| crate::viewport::model_bounds(&app));
    assert_eq!(w.tessellate_ms, 0.0, "model_bounds after Update Links must not tessellate cold bodies on the window thread");
    assert!(
        crate::open_meshing::shown_world(&app).bodies.iter().all(|b| b.reference_ready()),
        "cold rebuilt bodies are not handed synchronously to the viewport"
    );
    assert_eq!(app.cam, saved_cam, "Update Links preserves the camera");

    let mut now = 1e6;
    while crate::open_meshing::active(&app) {
        assert!(std::time::Instant::now() < deadline, "Update Links open_meshing finished");
        now += 1.0;
        crate::open_meshing::refresh(&mut app, now);
        crate::open_meshing::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let world = crate::open_meshing::session_world(&app.session);
    assert!(!world.bodies.is_empty() && world.bodies.iter().all(|b| b.reference_ready()));
    assert_eq!(crate::open_meshing::shown_world(&app).bodies.len(), world.bodies.len());
    assert_eq!(app.cam, saved_cam, "finishing Update Links meshing keeps the camera");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Synthetic before/after benchmark: switching back to a tab with 30 curved bodies at Fine quality
/// (one body warm, 29 still cold after a second tab interrupted open meshing) and running
/// `model_bounds` + `build_scene` on the UI thread (#33128).
#[test]
#[ignore]
fn tab_switch_cold_assembly_bench() {
    use solidcraft_engine::doc::display_quality::DisplayQuality;
    let ctx = crate::fonts::test_context();
    let mut s1 = solidcraft_engine_app::session();
    for k in 0..30 {
        let x = f64::from(k % 6) * 40.0;
        let y = f64::from(k / 6) * 40.0;
        let op = if k == 0 { "join" } else { "new" };
        s1.execute("solid.cylinder", &json!({"base": [x, y, 0], "radius": 12, "height": 30, "operation": op})).unwrap();
    }
    let world1 = crate::open_meshing::session_world(&s1);
    assert_eq!(world1.bodies.len(), 30);
    // Warm only body 0 at Fine quality, leaving the other 29 cold as after an interrupted open.
    crate::open_meshing::warm(&world1.bodies[0], true, true, &std::collections::HashSet::new(), DisplayQuality::Fine);

    let mut app = SolveApp::new(s1, Default::default());
    let previous = solidcraft_engine::doc::display_quality::current();
    app.preferences.display_quality = "fine".into();
    crate::prefs::apply(&mut app, &ctx);
    solidcraft_engine::doc::display_quality::set_current(previous);
    app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: true,
        oit: false,
        edges: false,
    });
    app.viewport.rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));

    let mut s2 = solidcraft_engine_app::session();
    s2.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    crate::documents::open_tab(&mut app, s2).unwrap();
    crate::open_meshing::without_threads(|| {
        crate::open_meshing::start(&mut app, None);
        crate::open_meshing::refresh(&mut app, 1e6);
        crate::open_meshing::tick(&mut app, &ctx);
    });

    let t0 = std::time::Instant::now();
    let (_, work) = solidcraft_engine::kernel::profile::capture(|| {
        crate::documents::switch(&mut app, 0);
        let _ = crate::viewport::model_bounds(&app);
        let _ = crate::viewport::build_scene(&app);
    });
    let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("TABSWITCH_BENCH wall_ms={wall_ms:.2} tessellate_ms={:.2} bodies={}", work.tessellate_ms, world1.bodies.len());
}

/// Update Links accepted while the open is still meshing keeps that open's Home picture and its
/// framing on the finished meshes; a switch to another tab drops both (#33128).
#[test]
fn reload_while_open_meshing_is_active_keeps_remember_and_tab_switch_does_not_leak_it() {
    let dir = scratch("reload-open-meshing");
    let part = dir.join("plate.solidcraft");
    let case = dir.join("case.solidcraft");
    let save_part = |height: f64| {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": height})).unwrap();
        s.execute("file.save", &json!({"path": part, "cache": false})).unwrap();
    };
    save_part(5.0);

    let ctx = crate::fonts::test_context();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let finish = |app: &mut SolveApp| {
        let mut now = 1e6;
        while crate::open_meshing::active(app) {
            assert!(std::time::Instant::now() < deadline, "open_meshing finished");
            now += 1.0;
            crate::open_meshing::refresh(app, now);
            crate::open_meshing::tick(app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
    app.run("component.insert_design", json!({"path": part})).unwrap();
    app.run("file.save", json!({"path": case})).unwrap();
    // Saving drew a Home picture of its own: only the open's is looked at below.
    app.home = Default::default();
    app.home.open = false;

    let key = case.to_string_lossy().into_owned();
    crate::open_meshing::start(&mut app, Some(key.clone()));
    let outline_cam = app.cam;
    save_part(60.0);
    app.start("component.update_links");
    while !app.file_load.idle() {
        assert!(std::time::Instant::now() < deadline, "Update Links finished");
        crate::file_load::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(crate::open_meshing::active(&app), "the reloaded body is cold");
    finish(&mut app);
    assert!(crate::home::remembering(&app.home), "the reload keeps the open's Home picture");
    assert_ne!(app.cam, outline_cam, "the view framed from outlines is framed again on the new meshes");

    // Another tab must not draw its design under the first one's file.
    app.home = Default::default();
    app.home.open = false;
    crate::open_meshing::start(&mut app, Some(key));
    let mut other = solidcraft_engine_app::session();
    other.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    crate::documents::open_tab(&mut app, other).unwrap();
    finish(&mut app);
    assert!(!crate::home::remembering(&app.home), "a tab switch drops the other design's picture");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design saved to a file, then changed and autosaved by an app that stopped: the recovery
/// folder, the entry's id and the file.
fn stopped_app(dir: &std::path::Path) -> (std::path::PathBuf, String, String) {
    let file = dir.join("bracket.sc").to_string_lossy().to_string();
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    s.execute("file.save_as", &json!({"path": file})).unwrap();
    s.execute("solid.cylinder", &json!({"radius": 4, "height": 50, "base": [100, 0, 0], "operation": "new"})).unwrap();
    let recovery = dir.join("recovery");
    let mut saver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
    assert!(saver.save(&s).unwrap());
    drop(saver);
    let id = solidcraft_engine::recovery::orphans(&recovery).pop().unwrap().id;
    (recovery, id, file)
}

fn recover_params(recovery: &std::path::Path, id: &str) -> serde_json::Value {
    json!({"id": id, "dir": recovery.to_string_lossy()})
}

type Reply = std::sync::mpsc::Receiver<serde_json::Value>;

/// A program asks for `doc.recover`; its worker is held until the sender is used.
fn ask_to_recover(
    w: &mut Win,
    params: &serde_json::Value,
    turn: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> (Reply, std::sync::Arc<solidcraft_control::Ticket>, std::sync::mpsc::Sender<()>) {
    let (started, release) = hold_next(w);
    let (mut request, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "doc.recover", "params": params}));
    request.chat_turn = turn;
    let ticket = std::sync::Arc::clone(&request.ticket);
    assert!(ticket.take());
    assert!(crate::file_load::control(&mut w.app, request).is_none(), "a recovery goes to the file worker");
    let worker = started.recv_timeout(std::time::Duration::from_secs(60)).expect("file worker started");
    assert_ne!(worker, std::thread::current().id(), "the design is rebuilt on another thread");
    (reply, ticket, release)
}

fn answered(w: &mut Win, reply: &Reply) -> serde_json::Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        w.frame(vec![]);
        if let Ok(reply) = reply.try_recv() {
            return reply;
        }
        assert!(std::time::Instant::now() < deadline, "doc.recover was not answered");
        std::thread::yield_now();
    }
}

fn blank_window() -> Win {
    let mut w = Win::new();
    w.app.home.open = false;
    w
}

/// Every file of the recovery folder but the locks, with its bytes.
fn copies(recovery: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let files = std::fs::read_dir(recovery).unwrap().map(|e| e.unwrap().path());
    files
        .filter(|p| p.extension().is_none_or(|e| e != "lock"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), std::fs::read(&p).unwrap()))
        .collect()
}

/// The recovery copy is all there is of the design until it is in a tab: a recovery asked to
/// delete it (`discard`) that is cancelled, fails, loses its chat turn, its tab or its window while
/// it computes leaves the copy as it was, and it can be recovered again.
#[test]
fn a_recovery_that_does_not_land_never_touches_its_copy() {
    let dir = scratch("recover-keeps-copy");
    for way in ["cancelled", "turn stopped", "tab closed", "window closed", "damaged"] {
        let sub = dir.join(way.replace(' ', "-"));
        std::fs::create_dir_all(&sub).unwrap();
        let (recovery, id, _) = stopped_app(&sub);
        let mut w = blank_window();
        let mut params = recover_params(&recovery, &id);
        params["discard"] = json!(true);
        let turn = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (reply, ticket, release) = ask_to_recover(&mut w, &params, (way == "turn stopped").then(|| turn.clone()));
        w.frame(vec![]);
        if way == "damaged" {
            std::fs::write(recovery.join(format!("{id}.sc")), "no design").unwrap();
        }
        let before = copies(&recovery);
        assert!(before.len() >= 2, "{before:?}");
        match way {
            "cancelled" => {
                ticket.cancel();
            }
            "turn stopped" => turn.store(false, std::sync::atomic::Ordering::Relaxed),
            "tab closed" => {
                crate::documents::open_tab(&mut w.app, solidcraft_engine_app::session()).unwrap();
                crate::documents::close(&mut w.app, 0, true);
                assert_eq!(w.app.docs.count(), 1);
            }
            _ => {}
        }
        if way == "window closed" {
            drop(w);
            let _ = release.send(());
            // Nothing answers any more: give the worker the time a design this small takes.
            std::thread::sleep(std::time::Duration::from_millis(500));
        } else {
            let _ = release.send(());
            let reply = answered(&mut w, &reply);
            assert_eq!(reply["ok"], false, "{way}: {reply}");
            frames_until(&mut w, "the file worker ends", |app| app.file_load.idle());
            assert!(w.app.session.doc.features.is_empty(), "{way}: nothing landed");
        }
        assert_eq!(copies(&recovery), before, "{way}: the copy is as it was");
        assert!(solidcraft_engine::recovery::orphans(&recovery).iter().any(|e| e.id == id), "{way}: it is still offered");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `discard` the copy goes once the design is in and the tab's own autosave holds it; a
/// window that keeps no autosaves keeps the copy and says so. Without `discard` it stays.
#[test]
fn a_recovery_deletes_its_copy_only_once_another_holds_the_design() {
    let dir = scratch("recover-discard");
    for (way, autosaves, discard) in [("kept", true, false), ("handed over", true, true), ("no autosaves", false, true)] {
        let sub = dir.join(way.replace(' ', "-"));
        std::fs::create_dir_all(&sub).unwrap();
        let (recovery, id, _) = stopped_app(&sub);
        let mut w = blank_window();
        if autosaves {
            crate::recovery_ui::start(&mut w.app, &recovery, std::time::Duration::from_secs(3600));
            w.app.recoverable.clear();
        }
        let mut params = recover_params(&recovery, &id);
        params["discard"] = json!(discard);
        let (reply, _, release) = ask_to_recover(&mut w, &params, None);
        release.send(()).unwrap();
        let reply = answered(&mut w, &reply);
        assert_eq!(reply["ok"], true, "{way}: {reply}");
        let left = copies(&recovery);
        let there = left.contains_key(&format!("{id}.sc"));
        assert_eq!(there, way != "handed over", "{way}: {:?}", left.keys());
        assert_eq!(reply["result"]["warnings"].is_array(), way == "no autosaves", "{way}: {reply}");
        if way == "handed over" {
            let own = left.keys().find_map(|name| name.strip_suffix(".sc")).expect("the tab's own copy");
            let (doc, entry) = solidcraft_engine::recovery::load(&recovery, own).unwrap();
            assert_eq!((doc.features.len(), entry.path), (w.app.session.doc.features.len(), w.app.session.path.clone()));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A copy another app still writes stays, whatever `discard` says: that app may have put newer work
/// there since it was read, and would not write it again.
#[test]
fn a_recovery_keeps_the_copy_a_running_app_still_writes() {
    let dir = scratch("recover-held");
    let recovery = dir.join("recovery");
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    let mut running = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
    assert!(running.save(&s).unwrap());
    let mut w = blank_window();
    crate::recovery_ui::start(&mut w.app, &recovery, std::time::Duration::from_secs(3600));
    let mut params = recover_params(&recovery, &running.id);
    params["discard"] = json!(true);
    let (reply, _, release) = ask_to_recover(&mut w, &params, None);
    release.send(()).unwrap();
    let reply = answered(&mut w, &reply);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(w.app.session.doc.features.len(), 1);
    assert!(copies(&recovery).contains_key(&format!("{}.sc", running.id)), "the running app's copy stays");
    let warned = reply["result"]["warnings"][0].as_str().is_some_and(|why| why.contains(solidcraft_engine::recovery::IN_USE));
    assert!(warned, "{reply}");
    drop(running);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A batch that recovers a design and fails after it goes back to its checkpoint, which takes the
/// design out again: the copy it was told to delete is still there (the MCP `batch` tool sends
/// these commands one by one, as the app refuses such a batch).
#[test]
fn a_recovery_keeps_its_copy_while_a_checkpoint_can_take_the_design_out() {
    let dir = scratch("recover-rollback");
    let (recovery, id, _) = stopped_app(&dir);
    let mut w = blank_window();
    crate::recovery_ui::start(&mut w.app, &recovery, std::time::Duration::from_secs(3600));
    w.app.recoverable.clear();
    let mut params = recover_params(&recovery, &id);
    params["discard"] = json!(true);
    let checkpoint = w.app.run("edit.checkpoint", json!({})).unwrap()["checkpoint"].clone();
    let (reply, _, release) = ask_to_recover(&mut w, &params, None);
    release.send(()).unwrap();
    let reply = answered(&mut w, &reply);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(w.app.session.doc.features.len(), 2, "the design is in");
    let warned = reply["result"]["warnings"][0].as_str().is_some_and(|why| why.contains(solidcraft_engine::recovery::CHECKPOINT_OPEN));
    assert!(warned, "{reply}");
    assert!(w.app.run("solid.extrude", json!({"distance": "bogus +"})).is_err(), "the next step fails");
    w.app.run("edit.restore_checkpoint", json!({"checkpoint": checkpoint})).unwrap();
    assert!(w.app.session.doc.features.is_empty(), "the rollback took the design out");
    w.frame(vec![]);
    assert!(solidcraft_engine::recovery::orphans(&recovery).iter().any(|e| e.id == id), "its copy is still offered");
    // With no checkpoint open the copy goes.
    let mut w = blank_window();
    crate::recovery_ui::start(&mut w.app, &recovery, std::time::Duration::from_secs(3600));
    w.app.recoverable.clear();
    let (reply, _, release) = ask_to_recover(&mut w, &params, None);
    release.send(()).unwrap();
    let reply = answered(&mut w, &reply);
    assert!(reply["ok"] == true && reply["result"].get("warnings").is_none(), "{reply}");
    assert!(!copies(&recovery).contains_key(&format!("{id}.sc")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window draws while a program's recovery computes, and the design then takes the place of the
/// one its tab showed, with the reply and the design the command alone gives.
#[test]
fn the_window_keeps_drawing_while_a_program_recovers_a_design() {
    let dir = scratch("recover-frames");
    let (recovery, id, file) = stopped_app(&dir);
    let params = recover_params(&recovery, &id);
    let mut direct = solidcraft_engine_app::session();
    let mut expected = direct.execute("doc.recover", &params).unwrap();
    let mut w = blank_window();
    let (blank, tab) = (w.app.session.doc.clone(), w.app.docs.active_tab());
    let (reply, _, release) = ask_to_recover(&mut w, &params, None);
    for _ in 0..5 {
        w.frame(vec![]);
        assert!(w.app.file_load.busy() && reply.try_recv().is_err(), "frames finish before the worker is released");
        assert!(std::sync::Arc::ptr_eq(&w.app.session.doc, &blank), "the design shown stays until then");
    }
    release.send(()).unwrap();
    let reply = answered(&mut w, &reply);
    expected["document_id"] = json!(w.app.session.document_id);
    assert_eq!(reply, json!({"ok": true, "result": expected}));
    assert_eq!((w.app.docs.count(), w.app.docs.current_tab()), (1, tab), "in the tab that asked");
    assert_eq!(fingerprint(&w.app.session), fingerprint(&direct));
    assert!(w.app.session.is_dirty(), "a recovered design is not saved");
    assert!(w.app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &file)));
    assert!(solidcraft_engine::recovery::orphans(&recovery).iter().any(|e| e.id == id), "not asked to delete the copy");
    let steps = [json!({"command": "doc.recover", "params": params})];
    assert!(crate::control::batch_refusal(&steps).is_some_and(|why| why.contains("loads a file")), "a batch would compute it in one frame");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The design a recovery replaces is the one of the tab it was asked in, shown or not, and only
/// while it is as it was then with nothing unsaved: a design changed meanwhile, or that had
/// changes already, keeps its tab and the recovered one gets its own. The reply says where the
/// design is when it is not the one shown, and only then.
#[test]
fn a_recovery_never_takes_the_place_of_a_changed_design() {
    let dir = scratch("recover-place");
    let (recovery, id, file) = stopped_app(&dir);
    let params = recover_params(&recovery, &id);
    let edit = |w: &mut Win| w.app.run("solid.box", json!({"length": 7, "width": 7, "height": 7})).unwrap();
    let recovered = |s: &Session| s.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &file)) && s.doc.features.len() == 2;
    for way in ["changed meanwhile", "changed before", "another tab shown", "changed behind"] {
        let mut w = blank_window();
        if way == "changed before" {
            edit(&mut w);
        }
        let tab = w.app.docs.active_tab();
        let (reply, _, release) = ask_to_recover(&mut w, &params, None);
        if way == "changed meanwhile" || way == "changed behind" {
            edit(&mut w);
        }
        if way == "another tab shown" || way == "changed behind" {
            crate::documents::open_tab(&mut w.app, solidcraft_engine_app::session()).unwrap();
            assert_ne!(w.app.docs.current_tab(), tab);
        }
        let shown = w.app.docs.current_tab();
        release.send(()).unwrap();
        let reply = answered(&mut w, &reply);
        assert_eq!(reply["ok"], true, "{way}: {reply}");
        let asked = if w.app.docs.current_tab() == tab { &w.app.session } else { &w.app.docs.slot_for_tab(tab).expect("its tab").session };
        if way == "another tab shown" {
            assert!(recovered(asked), "{way}: the tab that asked has it");
            assert_eq!((w.app.docs.count(), w.app.docs.current_tab()), (2, shown), "{way}: the person stays where they are");
            assert!(w.app.session.doc.features.is_empty() && asked.is_dirty());
            let warnings = reply["result"]["warnings"].as_array().expect("it is not shown");
            assert_eq!(warnings.len(), 1, "{reply}");
            let where_it_is = warnings[0].as_str().unwrap();
            assert!(where_it_is.contains("behind the one shown, in tab 1 of 2") && where_it_is.contains(&asked.document_id), "{reply}");
            assert!(where_it_is.contains("acts on the one shown"), "a program that is no Assistant names it: {reply}");
        } else {
            assert!(asked.doc.features.len() == 1 && asked.path.is_none() && asked.is_dirty(), "{way}: its changes are there");
            assert_eq!(w.app.docs.count(), if way == "changed behind" { 3 } else { 2 }, "{way}");
            let all: Vec<&Session> = std::iter::once(&w.app.session).chain(w.app.docs.background()).collect();
            assert_eq!(all.into_iter().filter(|s| recovered(s)).count(), 1, "{way}: in a tab of its own");
            assert!(reply["result"]["warnings"][0].as_str().is_some_and(|why| why.contains("a tab of its own")), "{reply}");
            assert_eq!(reply["result"]["warnings"].as_array().map(Vec::len), Some(1), "{way}: it is shown, so nothing else is said: {reply}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Assistant's turn that asked goes on with the design it recovered: in its tab, or in the one
/// the design got because the Assistant's had unsaved changes, shown or behind.
#[test]
fn the_assistants_turn_goes_on_with_the_design_it_recovered() {
    let dir = scratch("recover-turn");
    let (recovery, id, file) = stopped_app(&dir);
    let params = recover_params(&recovery, &id);
    for (changed, follow) in [(false, true), (true, true), (true, false)] {
        let mut w = blank_window();
        w.app.preferences.agent_shared_session = false;
        w.app.preferences.agent_follow_opened_tabs = follow;
        if changed {
            w.app.run("solid.box", json!({"length": 7, "width": 7, "height": 7})).unwrap();
        }
        let tab = w.app.docs.active_tab();
        w.app.agent_chat.start_test_turn(&w.app.session, Some(tab));
        let turn = w.app.agent_chat.active_turn().unwrap();
        let (reply, _, release) = ask_to_recover(&mut w, &params, Some(turn.clone()));
        release.send(()).unwrap();
        let reply = answered(&mut w, &reply);
        assert_eq!(reply["ok"], true, "{changed} {follow}: {reply}");
        assert_eq!(w.app.docs.count(), if changed { 2 } else { 1 }, "{changed} {follow}");
        assert_eq!(w.app.docs.current_tab() == tab, !changed || !follow, "{changed} {follow}: shown as the preference says");
        assert!(turn.load(std::sync::atomic::Ordering::Relaxed) && w.app.agent_chat.has_active_turn(), "{changed} {follow}: the turn goes on");
        let target = w.app.agent_chat.target_tab().unwrap_or_else(|| w.app.docs.current_tab());
        let s = if target == w.app.docs.current_tab() { &w.app.session } else { &w.app.docs.slot_for_tab(target).expect("its tab").session };
        assert!(s.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &file)), "{changed} {follow}: on the recovered design");
        let warnings = reply["result"]["warnings"].as_array().cloned().unwrap_or_default();
        let behind = warnings.iter().filter_map(serde_json::Value::as_str).find(|w| w.contains("behind the one shown"));
        assert_eq!(behind.is_some(), changed && !follow, "{changed} {follow}: said only when it is not shown: {reply}");
        assert!(behind.is_none_or(|w| w.contains(&s.document_id) && w.contains("Your next commands act on it there")), "{reply}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file named from the folder SolidCraft was started in (`solidcraft part.sc`) is kept by its
/// whole path: the recent list, the designs reopened at the next start and recovery are read
/// from whatever folder that start has.
#[test]
#[cfg(unix)]
fn a_design_opened_by_a_relative_path_is_kept_by_its_whole_path() {
    let dir = scratch("relative-open");
    let cwd = std::env::current_dir().unwrap();
    let up: std::path::PathBuf = cwd.components().skip(1).map(|_| "..").collect();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
    for (name, read_only) in [("typed.solidcraft", false), ("typed-read-only.solidcraft", true)] {
        let file = dir.join(name);
        s.execute("file.save_as", &json!({"path": file})).unwrap();
        let typed = up.join(file.strip_prefix("/").unwrap()).to_string_lossy().into_owned();

        let mut w = Win::new();
        if read_only {
            w.app.open_chosen_file_read_only(&typed);
        } else {
            w.app.open_chosen_file(&typed);
        }
        frames_until(&mut w, "the design opens", |app| app.file_load.idle() && app.session.path.is_some());

        let kept = w.app.session.path.clone().unwrap();
        assert!(std::path::Path::new(&kept).is_absolute(), "the tab's file: {kept}");
        assert_eq!(w.app.session.read_only, read_only);
        assert_eq!(w.app.home.recent.first(), Some(&kept), "Open Recent");
        assert!(crate::documents::same_path(&kept, &file.to_string_lossy()), "{kept}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
