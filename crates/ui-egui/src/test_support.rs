//! Headless test fixtures. Callers retain frame counts, input and command parameters.
use crate::{Services, SolveApp, scenario::Harness};
use serde_json::{Value, json};
use solidcraft_engine::Sel;

// The generic frame and event helpers are the kit's; SolidCraft's tests use them under these names.
pub(crate) use crate::ui_kit::test_support::{each_shape, key, pointer, raw_frame as frame, text_shapes};

/// What SolidCraft installs into the shared crates before its first frame: its catalogs, its
/// icons, its tab table, its navigation slots and its built-in themes. A test that reads theme files or draws icons without an app or a
/// test context ([`crate::fonts::test_context`]) calls it first.
/// The UI kit crate's sources (`crates/ui-kit/src`), which SolidCraft's source guards read beside
/// its own.
pub(crate) fn kit_src() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui-kit/src")
}

/// The kit's components and their tests, as paths in [`kit_src`]. The source guards hold them to
/// the rules of SolidCraft's own UI code (they are drawn from the kit's controls), not to the
/// kit's.
pub(crate) const KIT_COMPONENTS: &[&str] = &[
    "app_bar.rs",
    "app_bar_tests.rs",
    "blur.rs",
    "blur.wgsl",
    "blur_native.rs",
    "frame.rs",
    "history_bar.rs",
    "history_bar_tests.rs",
    "nav_bar.rs",
    "nav_bar_layout.rs",
    "nav_bar_tests.rs",
    "navigation_bar.rs",
    "panel_runtime",
    "prefs_window.rs",
    "prefs_window_tests.rs",
    "ribbon.rs",
    "ribbon_tests.rs",
    "start_page.rs",
    "theme_files.rs",
    "theme_options.rs",
    "view_compass.rs",
    "window_chrome",
    "window_chrome.rs",
];

/// Whether `path` (under [`kit_src`]) is kit code proper rather than one of its components.
pub(crate) fn in_kit(path: &std::path::Path) -> bool {
    path.strip_prefix(kit_src()).is_ok_and(|relative| !KIT_COMPONENTS.iter().any(|component| relative.starts_with(component)))
}

/// Every file of the kit crate's sources with the name the source guards give it: `ui_kit/<path>`
/// for kit code, the bare path for a component (the names they had in `ui-egui`).
pub(crate) fn kit_files() -> Vec<(std::path::PathBuf, String)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { walk(&path, out) } else { out.push(path) }
        }
    }
    let root = kit_src();
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let relative = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let relative = if relative == "lib.rs" { "mod.rs".to_string() } else { relative };
            let name = if in_kit(&path) { format!("ui_kit/{relative}") } else { relative };
            (path, name)
        })
        .collect()
}

/// The file a source guard names (`ui_kit/<path>`, a component, or a SolidCraft file).
pub(crate) fn guard_file(name: &str) -> std::path::PathBuf {
    if let Some(kit) = name.strip_prefix("ui_kit/") {
        return kit_src().join(if kit == "mod.rs" { "lib.rs" } else { kit });
    }
    if KIT_COMPONENTS.iter().any(|component| name.starts_with(component)) {
        let kit_path = kit_src().join(name);
        if kit_path.exists() {
            return kit_path;
        }
    }
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(name)
}

pub(crate) fn host_data() {
    crate::i18n::install();
    solidcraft_look::install_tables();
    crate::workspace::install_tabs();
    crate::navigation_slots::install();
}

pub(crate) fn app_with_script(script: Value) -> SolveApp {
    let mut session = solidcraft_engine_app::session();
    session.run_script(&script).unwrap();
    SolveApp::new(session, Services::default())
}

pub(crate) fn sample_app() -> SolveApp {
    app_with_script(solidcraft_engine::sample::script())
}

pub(crate) fn run_all(app: &mut SolveApp, commands: Vec<(String, Value)>) {
    for (id, params) in commands {
        app.run(&id, params).unwrap();
    }
}

/// Run `id` for a test fixture. A command Assemble mode refuses (one that builds geometry) runs
/// with the mode left for it and entered again after, so a fixture can add a part between drags.
pub(crate) fn run_around_assemble(app: &mut SolveApp, id: &str, params: Value) -> Result<Value, String> {
    use solidcraft_engine::cmd::mode::{Verdict, verdict};
    let blocked = solidcraft_engine::find_command(id).is_some_and(|spec| verdict(&app.session, spec) == Verdict::Blocked);
    if !blocked || !app.session.assembling() {
        return app.run(id, params);
    }
    app.run("assemble.finish", json!({}))?;
    let reply = app.run(id, params);
    app.run("assemble.begin", json!({}))?;
    reply
}

pub(crate) fn play(h: &mut Harness) {
    while !h.app.synthetic.is_empty() {
        h.frame();
    }
    h.frames(2);
}

pub(crate) fn click(h: &mut Harness, handle: &str) {
    assert!(crate::scenario::handle_at(handle).is_some(), "{handle} is not drawn: {:?}", crate::scenario::handles(""));
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.frames(3);
}

/// One component named Block, with its original occurrence free and the root active.
pub(crate) fn component_box() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name":"Block","grounded":false})).unwrap();
    let component = part["component"].as_u64().unwrap();
    let occurrence = part["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    (h, component, occurrence)
}

/// Named 20 × 20 × 10 boxes with A grounded; preserve the caller's command entry point.
pub(crate) fn grounded_boxes(parts: &[(&str, i32)], mut run: impl FnMut(&str, Value) -> Value) {
    for (name, x) in parts {
        run("component.activate", json!({"component":"root"}));
        run("component.create", json!({"name":name}));
        run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[x,0,0]}));
    }
    run("component.activate", json!({"component":"root"}));
    run("occurrence.ground", json!({"occurrence":"A:1","grounded":true}));
}

/// Text with its first outline selected; callers decide when to start tools and draw.
pub(crate) fn selected_text(text: &str, at: [i32; 2]) -> (Harness, String, String) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let result = h.app.run("sketch.text", json!({"text":text,"at":at,"height":10})).unwrap();
    let link = result["link"].as_str().unwrap().to_owned();
    let curve = result["curves"][0].as_str().unwrap().to_owned();
    h.app.session.selection = vec![Sel::SketchCurve { id: curve.clone(), sketch: None }];
    (h, link, curve)
}

/// SolidCraft's two-colour built-in themes (1-bit and 1-bit Dark): pure black and white, so a few
/// looks other themes tell apart by colour are told apart by text or shape instead.
pub(crate) fn is_two_colour(id: &str) -> bool {
    matches!(id, "1-bit" | "1-bit-dark")
}

/// A theme file with per-tab tables for SolidCraft's tabs (`tests/fixtures/theme-tabs.json`).
pub(crate) fn tab_fixture(base: &str) -> crate::theme_files::ThemeFile {
    let catalog: serde_json::Value = serde_json::from_str(include_str!("../tests/fixtures/theme-tabs.json")).unwrap();
    crate::theme_files::from_value(&catalog[base]).unwrap()
}

/// What lights up with the pointer at `p` ([`crate::viewport::follow_pointer_without_frame`]
/// compares it).
pub(crate) fn lit(h: &Harness, p: egui::Pos2) -> String {
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("the viewport was laid out"));
    crate::viewport::hover_drawn(&crate::viewport::candidate(&h.app, &crate::viewport::pick(&h.app, &proj, p)).map(|(hit, _)| hit))
}

/// Points around `at`, from 10 to 160 screen points away, that light up what `at` does and that
/// `skip` leaves.
pub(crate) fn lit_alike_around(h: &Harness, at: egui::Pos2, skip: impl Fn(egui::Pos2) -> bool) -> Vec<egui::Pos2> {
    let want = lit(h, at);
    (10..=160)
        .step_by(6)
        .flat_map(|r| (0..24).map(move |k| at + egui::Vec2::angled(k as f32 * std::f32::consts::TAU / 24.0) * r as f32))
        .filter(|p| !skip(*p) && lit(h, *p) == want)
        .collect()
}

thread_local! {
    /// How far [`skip_wall_clock`] moved this test's wall clock on.
    static WALL_CLOCK_SKIPPED_MS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

/// Move the wall clock ([`crate::now_ms`]) on by `ms` for this test's thread, as a machine so
/// loaded that `ms` go by between two frames.
pub(crate) fn skip_wall_clock(ms: f64) {
    WALL_CLOCK_SKIPPED_MS.with(|s| s.set(s.get() + ms));
}

/// How far this test's wall clock was moved on ([`crate::now_ms`] adds it).
pub(crate) fn wall_clock_skipped_ms() -> f64 {
    WALL_CLOCK_SKIPPED_MS.with(std::cell::Cell::get)
}

thread_local! {
    /// The status clock of the scenario harness running on this test's thread, in ms.
    static HARNESS_STATUS_CLOCK_MS: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// Sets the harness's status clock, which an app without its own ([`crate::SolveApp::status_clock_ms`]
/// is `None` until its first frame) ages its status message on.
pub(crate) fn set_harness_status_clock(ms: f64) {
    HARNESS_STATUS_CLOCK_MS.with(|c| c.set(Some(ms)));
}

/// The harness's status clock on this thread, if a harness has run.
pub(crate) fn harness_status_clock() -> Option<f64> {
    HARNESS_STATUS_CLOCK_MS.with(std::cell::Cell::get)
}

/// Save the complete native panel, including its feature footer, for requested visual evidence.
pub(crate) fn capture_tool_panel(app: &mut SolveApp, path: std::ffi::OsString) {
    capture_tool_panel_with_card(app, path, None);
}

pub(crate) fn capture_tool_panel_with_card(app: &mut SolveApp, path: std::ffi::OsString, open_card: Option<&str>) {
    let ctx = crate::fonts::test_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 3200.0));
    let mut textures = Default::default();
    for index in 0..7 {
        let mut events = Vec::new();
        if let Some(title) = open_card.filter(|_| matches!(index, 3 | 4)) {
            let pos = crate::scenario::handle_at(&format!("dialog:card_header:{title}")).unwrap();
            events.push(egui::Event::PointerMoved(pos));
            events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: index == 3, modifiers: Default::default() });
        } else if index == 5 {
            events.push(egui::Event::PointerGone);
        }
        let frame = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| crate::dialogs::show(app, ui.ctx()));
        crate::ui_kit::test_textures_update(&mut textures, &frame.textures_delta);
        if index == 6 {
            let rect = crate::scenario::rect_of("dialog:header").unwrap().union(crate::scenario::rect_of("dialog:footer").unwrap());
            crate::ui_kit::test_raster(&ctx, frame.shapes, frame.pixels_per_point, rect.expand(5.0), &textures).save(&path).unwrap();
        }
    }
}

/// A body with a readable record whose backend cannot make its display triangles.
pub(crate) fn untessellatable_body(name: &str, model: &solidcraft_engine::doc::ModelBody) -> solidcraft_engine::doc::ModelBody {
    use solidcraft_engine::kernel::{Body, api};
    use std::sync::Arc;

    #[derive(Debug)]
    struct Broken(api::record::brep::Brep);
    impl api::HeldBody for Broken {
        fn backend(&self) -> api::BackendId {
            api::BackendId("test")
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn export(&self) -> Result<api::Exported, api::BackendError> {
            Ok(api::Exported { record: self.0.clone(), history: None })
        }
        fn tessellate(&self, _: f64, _: Option<f64>) -> Option<Result<api::HeldMesh, api::BackendError>> {
            Some(Err(api::BackendError::Failed("missing boss boundary".into())))
        }
    }

    let broken = Body::held(Arc::new(Broken(model.body.try_record().unwrap().clone())));
    solidcraft_engine::doc::ModelBody::new(name.into(), broken, 2)
}

/// The size arrows of an open window as a test pulls them (`canvas::size_arrows`).
pub(crate) mod sizes {
    use cad_values::Vec3;
    use solidcraft_engine::geom::prelude::*;

    use super::*;

    /// A value without the zeros a pull writes behind the point: `10.00 mm` is `10 mm`.
    pub(crate) fn short(text: &str) -> String {
        match text.rsplit_once(' ') {
            Some((number, unit)) if number.contains('.') => format!("{} {unit}", number.trim_end_matches('0').trim_end_matches('.')),
            _ => text.to_string(),
        }
    }

    /// The text of the size `key` in the open window, [`short`].
    pub(crate) fn text(h: &Harness, key: &str) -> String {
        let d = h.app.dialog.as_ref().expect("a window is open");
        short(crate::hole_params::text(&d.kind, key).unwrap_or_else(|| panic!("no field {key}")))
    }

    /// Writes `text` in the field of the size `key`.
    pub(crate) fn set(h: &mut Harness, key: &str, text: &str) {
        let d = h.app.dialog.as_mut().expect("a window is open");
        *crate::hole_params::text_mut(&mut d.kind, key).unwrap_or_else(|| panic!("no field {key}")) = text.into();
        h.settle();
    }

    /// The size arrows drawn in the last frame, by name.
    pub(crate) fn shown(h: &mut Harness) -> Vec<String> {
        // The names are the last frame's of any window, and a test may have two.
        h.frames(1);
        let r = h.call("ui.handles", json!({"prefix": "size:"}));
        let mut names: Vec<String> =
            r["result"].as_array().into_iter().flatten().filter_map(|x| Some(x["name"].as_str()?.strip_prefix("size:")?.to_string())).collect();
        names.sort();
        names
    }

    /// The point `p` on the screen.
    pub(crate) fn screen(h: &mut Harness, p: Vec3) -> [f64; 2] {
        h.at(&json!({"world": [p.x, p.y, p.z]})).unwrap()
    }

    /// The grip of `key` on a feature at `foot`, and the screen point that pulls it as far as `by`
    /// goes in the model.
    pub(crate) fn pull_points(h: &mut Harness, key: &str, foot: Vec3, by: Vec3) -> ([f64; 2], [f64; 2]) {
        let tip = h.at(&json!({"handle": format!("size:{key}")})).unwrap_or_else(|e| panic!("the {key} arrow: {e}"));
        let (from, to) = (screen(h, foot), screen(h, foot + by));
        (tip, [tip[0] + to[0] - from[0], tip[1] + to[1] - from[1]])
    }

    pub(crate) fn pull(h: &mut Harness, key: &str, foot: Vec3, by: Vec3) {
        let (from, to) = pull_points(h, key, foot, by);
        h.step(&json!({"drag": [from, to], "steps": 12})).unwrap();
        h.settle();
    }

    /// Pulls the size `key`, which is `was`, presses Esc before it is let go, and expects `was` in
    /// the window, which stays open.
    pub(crate) fn pull_and_escape(h: &mut Harness, key: &str, foot: Vec3, by: Vec3) {
        let was = text(h, key);
        let (from, to) = pull_points(h, key, foot, by);
        press(h, from, None);
        press(h, from, Some(true));
        press(h, to, None);
        assert_ne!(text(h, key), was, "{key} follows the pointer");
        let esc = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![esc(true)]);
        h.frame_with(vec![esc(false)]);
        assert_eq!(text(h, key), was, "Esc brings {key} back");
        press(h, to, Some(false));
        h.settle();
        assert_eq!(text(h, key), was, "{key} once let go");
    }

    /// Moves the pointer to `at`, and presses or lets go there.
    fn press(h: &mut Harness, at: [f64; 2], press: Option<bool>) {
        let pos = egui::pos2(at[0] as f32, at[1] as f32);
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if let Some(pressed) = press {
            events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        }
        h.frame_with(events);
        h.frame();
    }

    /// Presses OK, and expects the window to close with one step to undo.
    pub(crate) fn ok(h: &mut Harness) {
        let undo = h.app.session.undo.len();
        h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "OK closed the window: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one step to undo");
    }

    /// Edit Feature on the last feature.
    pub(crate) fn edit(h: &mut Harness) {
        let name = h.app.session.doc.features.last().expect("a feature").name.clone();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
        h.settle();
    }

    /// The volume of all bodies, `expected` to 0.05 mm³.
    pub(crate) fn expect_volume(h: &mut Harness, expected: f64) {
        let volume = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - expected).abs() < 0.05, "{volume} for {expected}");
    }

    /// Every arrow of `keys` and the Height's is in the open view, clear of the window and of the
    /// others by 24 points, in a window of 1280 × 720 and of 960 × 600; `each` then pulls them.
    pub(crate) fn expect_in_reach(h: &mut Harness, keys: &[&str], mut each: impl FnMut(&mut Harness)) {
        for window in [[1280, 720], [960, 600]] {
            h.call("ui.resize", json!({"width": window[0], "height": window[1]}));
            h.settle();
            let mut sorted = keys.to_vec();
            sorted.sort_unstable();
            assert_eq!(shown(h), sorted, "{window:?}");
            let names: Vec<String> = keys.iter().map(|key| format!("size:{key}")).chain(["arrow".into()]).collect();
            let grips: Vec<egui::Pos2> = names
                .iter()
                .map(|name| {
                    h.at(&json!({"handle": name}))
                        .map(|at| egui::pos2(at[0] as f32, at[1] as f32))
                        .unwrap_or_else(|e| panic!("{name} in {window:?}: {e}"))
                })
                .collect();
            let (view, panel) = (h.app.viewport.rect.expect("a view"), h.app.viewport.dialog_rect.expect("the window"));
            for (i, grip) in grips.iter().enumerate() {
                let open = view.shrink(10.0).contains(*grip) && !panel.expand(10.0).contains(*grip);
                assert!(open, "{} in {window:?}: {grip:?} {view:?} {panel:?}", names[i]);
                assert!(grips[..i].iter().all(|other| other.distance(*grip) >= 24.0), "{} in {window:?}: {names:?} {grips:?}", names[i]);
            }
            each(h);
        }
    }
}
