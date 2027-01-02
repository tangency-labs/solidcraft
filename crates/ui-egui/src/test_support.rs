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

/// The commands after which the sample's Fillet1 fails, and nothing else of it, whatever fillets the
/// kernel can make: its radius is a formula, 6 mm as before at the sample's width, that divides by
/// zero at 5 mm. The formula's long name is in the error, so that it takes more than one line.
pub(crate) fn failing_fillet() -> Vec<(String, Value)> {
    let radius = "corner_radius_with_no_value_once_the_plate_is_only_5_mm_wide";
    vec![
        ("parameters.change".into(), json!({"name": radius, "expression": "6 mm * (75 mm / (width - 5 mm))"})),
        ("timeline.edit".into(), json!({"feature": "Fillet1", "set": {"radius": radius}})),
        ("parameters.change".into(), json!({"name": "width", "expression": "5 mm"})),
    ]
}

/// The sample with Fillet1 failing ([`failing_fillet`]).
pub(crate) fn failing_sample() -> SolveApp {
    let mut app = sample_app();
    run_all(&mut app, failing_fillet());
    app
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
    /// When [`stop_wall_clock`] stopped this test's wall clock, in ms.
    static WALL_CLOCK_STOPPED_MS: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// Move the wall clock ([`crate::now_ms`]) on by `ms` for this test's thread, as a machine so
/// loaded that `ms` go by between two frames.
pub(crate) fn skip_wall_clock(ms: f64) {
    WALL_CLOCK_SKIPPED_MS.with(|s| s.set(s.get() + ms));
}

/// The wall clock stands still for this test's thread while this is held.
#[must_use = "the clock runs again when this is dropped"]
pub(crate) struct StoppedWallClock(());

/// Stop the wall clock ([`crate::now_ms`]) for this test's thread, so that a slow machine lets no
/// time go by between two frames. [`skip_wall_clock`] still moves it on.
pub(crate) fn stop_wall_clock() -> StoppedWallClock {
    let now = crate::now_ms() - wall_clock_skipped_ms();
    WALL_CLOCK_STOPPED_MS.with(|s| s.set(Some(now)));
    StoppedWallClock(())
}

impl Drop for StoppedWallClock {
    fn drop(&mut self) {
        WALL_CLOCK_STOPPED_MS.with(|s| s.set(None));
    }
}

/// When this test's wall clock was stopped, if it stands still.
pub(crate) fn wall_clock_stopped_at() -> Option<f64> {
    WALL_CLOCK_STOPPED_MS.with(std::cell::Cell::get)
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

/// Hold the top face of a 60 × 40 plate while crossing a cap whose centre is
/// offset from the plate's. Both clicks project to the same screen position.
pub(crate) fn pick_covered_plate_center(command: &str, through: bool) -> Harness {
    use solidcraft_engine::geom::prelude::*;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":60,"width":40,"height":10,"body_name":"Plate"})).unwrap();
    h.app.run("solid.box", json!({"corner":[20,8,12],"length":26,"width":24,"height":2,"operation":"new_body","body_name":"Cap"})).unwrap();
    h.settle();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.camera", json!({"target":[30,20,5],"distance":160}));
    h.app.start(command);
    if command == "solid.align" {
        h.app.dialog.as_mut().unwrap().active = 1;
    }
    h.frames(3);
    assert!(!h.app.dialog.as_ref().unwrap().point_pick_through);
    if through {
        if command == "inspect.measure" {
            h.step(&json!({"click":{"handle":"dialog:section:Options"}})).unwrap();
            h.frames(30);
        }
        h.step(&json!({"click":{"handle":"dialog:Pick through bodies with Shift"}})).unwrap();
        assert!(h.app.dialog.as_ref().unwrap().point_pick_through);
    }
    h.step(&json!({"move":{"world":[8,30,10]}})).unwrap();
    // Scenario clicks first hover without modifiers. Keep Shift down across
    // the whole crossing here, including the frame that moves over the cap.
    let [x, y] = h.at(&json!({"world":[30,20,10]})).unwrap();
    h.frame_with_modifiers(vec![egui::Event::PointerMoved(egui::pos2(x as f32, y as f32))], egui::Modifiers::SHIFT);
    assert!(h.app.viewport.holding_points);
    assert!(h.app.viewport.woken.points.iter().any(|p| p.body == "Plate" && p.at.dist(cad_values::Vec3::new(30., 20., 10.)) < 1e-6));
    h.call("ui.click", json!({"x":x,"y":y,"shift":true}));
    h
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
