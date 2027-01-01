//! Actual app evidence for disclosure states, rendered from egui meshes without a GPU.
use crate::raster;

use egui::{ColorImage, Rect, TextureId};
use serde_json::json;
use solidcraft_engine::panels::LogicalRect;
use solidcraft_ui_egui::{
    panel_runtime::HostSection,
    scenario::{self, Harness},
    ui_kit::LayoutMode,
};
use std::collections::HashMap;

fn panel<'a>(h: &'a Harness, id: &str) -> &'a HostSection {
    h.app.universal_panel_frame().unwrap().layout.sections.iter().find(|section| section.instance.0 == id).unwrap()
}

fn rect(value: LogicalRect) -> Rect {
    Rect::from_min_size(egui::pos2(value.origin.x, value.origin.y), egui::vec2(value.size.width, value.size.height))
}

#[test]
fn appearance_and_browser_folds_keep_handles_and_render_both_states() {
    let previous = solidcraft_theme::is_dark();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/disclosure-review");
    std::fs::create_dir_all(&dir).unwrap();
    crate::support::run_parallel(&[false, true], |&dark| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1100,"height":1500}));
        h.call("ui.set", json!({"dark":dark}));
        h.app.ui.layout = LayoutMode::Floating;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        h.frames(3);
        for open in [true, false] {
            if !open {
                h.step(&json!({"click":{"handle":"dialog:collapse"}})).unwrap();
                let at = rect(panel(&h, "browser").collapse.unwrap()).center();
                h.step(&json!({"click":[at.x,at.y]})).unwrap();
            }
            assert_eq!(h.app.dialog.as_ref().unwrap().collapsed, !open);
            assert_eq!(panel(&h, "browser").collapsed, !open);
            assert_eq!(scenario::handle_at("fold:Bodies").is_some(), open);
            assert_eq!(scenario::handle_at("appearance:search").is_some(), open);
            // Fresh context transfers all textures to the software renderer, including fonts.
            h.ctx = egui::Context::default();
            solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
            solidcraft_theme::apply(&h.ctx);
            let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
            for _ in 0..3 {
                raster::paint(&mut h, &mut textures, vec![]);
            }
            let output = raster::paint(&mut h, &mut textures, vec![]);
            let screenshot = raster::raster(&mut h, &textures, output);
            let mode = if dark { "dark" } else { "light" };
            let state = if open { "open" } else { "closed" };
            raster::save_png(&screenshot, &dir.join(format!("{mode}-{state}.png")));
            for (name, rect) in [("appearance", scenario::rect_of("dialog:header").unwrap()), ("browser", rect(panel(&h, "browser").header))] {
                let bounds = rect.intersect(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(screenshot.width() as f32, screenshot.height() as f32)));
                let cropped =
                    image::imageops::crop_imm(&screenshot, bounds.left() as u32, bounds.top() as u32, bounds.width() as u32, bounds.height() as u32)
                        .to_image();
                raster::save_png(&cropped, &dir.join(format!("{mode}-{state}-{name}.png")));
            }
        }
    });
    solidcraft_theme::set_dark(previous);
}

#[test]
fn trim_cutting_sheet_and_missing_inputs_render_at_full_and_small_sizes() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    use solidcraft_ui_egui::dialogs;

    let dir = std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/trim-review"));
    std::fs::create_dir_all(&dir).unwrap();
    crate::support::run_parallel(&[(1280u32, 720u32), (640, 480)], |&(width, height)| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":width,"height":height}));
        for (command, params) in [
            ("sketch.create", json!({"plane":"XY","name":"FloorProfile"})),
            ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})),
            ("sketch.finish", json!({})),
            ("surface.patch", json!({"sketch":"FloorProfile","body_name":"Floor"})),
            ("sketch.create", json!({"plane":"XY","name":"CutterProfile"})),
            ("sketch.line", json!({"points":[[-5,3],[5,3],[15,7]],"ids":["c1","c2"]})),
            ("sketch.finish", json!({})),
            ("surface.extrude", json!({"sketch":"CutterProfile","curves":["c1","c2"],"start_offset":-5,"distance":10,"body_name":"Cutter"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        h.app.session.selection.clear();
        h.app.run("view.fit", json!({})).unwrap();
        h.app.start("surface.trim");
        h.ctx = egui::Context::default();
        solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut textures = HashMap::new();
        let size = egui::vec2(width as f32, height as f32);
        for state in ["missing", "ready"] {
            if state == "ready" {
                let dialog = h.app.dialog.as_mut().unwrap();
                dialog.inputs[0].items = vec![Sel::Body { name: "Floor".into() }];
                dialog.active = 1;
                dialog.pick(&h.app.session, Sel::Body { name: "Cutter".into() });
                dialog.inputs[2].items = vec![Sel::Face { body: "Floor".into(), index: 0, point: Vec3::new(2.0, 1.0, 0.0) }];
                let commands = dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
                assert_eq!(commands[0].1["tool"], json!({"body":"Cutter"}));
            }
            for _ in 0..8 {
                raster::paint_at(&mut h, &mut textures, vec![], size);
            }
            if state == "ready" {
                // Wait for completion rather than assuming a fixed number of frames finishes the worker.
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
                while std::time::Instant::now() < deadline {
                    raster::paint_at(&mut h, &mut textures, vec![], size);
                    if !h.app.preview.busy && (h.app.preview.active || h.app.preview.error.is_some()) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert!(h.app.preview.active && !h.app.preview.busy, "preview did not complete: {:?}", h.app.preview.error);
                assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
            }
            let output = raster::paint_at(&mut h, &mut textures, vec![], size);
            assert_eq!(scenario::rect_of("dialog:trim_missing_input").is_some(), state == "missing");
            assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(f64::from(state == "ready")));
            let img = raster::raster(&mut h, &textures, output);
            raster::save_png(&img, &dir.join(format!("trim-{width}-{height}-{state}.png")));
        }
    });
}

#[test]
fn render_browser_uses_shared_rows_in_both_lenses_and_themes() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/render-browser-review");
    std::fs::create_dir_all(&dir).unwrap();
    crate::support::run_parallel(&[false, true], |&dark| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
        h.app.run("solid.box", json!({"corner":[60,0,0],"length":10,"width":10,"height":10,"body_name":"Detail block"})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Plate"],"appearance":"ABS - Red"})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Detail block"],"appearance":"ABS - Blue"})).unwrap();
        h.call("ui.resize", json!({"width":1440,"height":1100}));
        h.call("ui.set", json!({"dark":dark}));
        h.app
            .run(
                "render.settings.set",
                json!({"name":"Studio","set":{"job":{"method":"gpu_path","options":{
                    "lighting":{"environment":[0.2,0.2,0.2],"sun":{"direction":[1,-1,-2],"angular_radius_rad":0.1,"radiance":[2,2,2]},
                        "area_lights":[{"center":[10,20,30],"u":[4,0,0],"v":[0,-2,0],"radiance":[1,1,1]}]}
                }}}}),
            )
            .unwrap();
        h.app.run("render.settings.set", json!({"name":"Detail","set":{"job":{"method":"raster"}}})).unwrap();
        h.call("ui.workspace", json!({"workspace":"render"}));
        h.ctx = egui::Context::default();
        solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
        for _ in 0..3 {
            raster::paint(&mut h, &mut textures, vec![]);
        }
        for lens in ["object", "look"] {
            if lens == "look" {
                let at = rect(panel(&h, "render-browser").actions.iter().find(|(id, _)| id.0 == "by-look").unwrap().1).center();
                // Capture texture uploads from the input frames too: the look rows may
                // introduce glyphs that were absent from the object lens.
                for pressed in [true, false] {
                    raster::paint(
                        &mut h,
                        &mut textures,
                        vec![
                            egui::Event::PointerMoved(at),
                            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                        ],
                    );
                }
            }
            for _ in 0..2 {
                raster::paint(&mut h, &mut textures, vec![]);
            }
            let output = raster::paint(&mut h, &mut textures, vec![]);
            for section in ["environment", "lights", "shots", "objects", "output"] {
                assert!(scenario::rect_of(&format!("render:tree:{section}")).is_some());
            }
            for action in ["render:tree:lights:add", "render:tree:light:0:solo", "render:tree:light:0:mute", "render:tree:shots:add"] {
                assert!(scenario::rect_of(action).is_some(), "{action}");
            }
            assert_eq!(solidcraft_theme::is_dark(), dark);
            assert_eq!(scenario::rect_of("render:tree:look:0").is_some(), lens == "look");
            let browser = rect(panel(&h, "render-browser").outer);
            let cropped = raster::raster_rect(&mut h, &textures, output, browser);
            raster::save_png(&cropped, &dir.join(format!("{}-{lens}.png", if dark { "dark" } else { "light" })));
        }
    });
}

#[test]
fn stand_up_memory_controls_apply_and_forget_with_visible_evidence() {
    use solidcraft_ui_egui::stand_up::Answer;
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/stand-up-memory-review");
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1400,"height":1200}));
    h.call("ui.prefs", json!({"open":"Design"}));
    h.frames(3);
    // Main's settings layout can put either row below the viewport. Reveal controls before
    // clicking, just as the current preference tests do, instead of relying on page height.
    let reveal = |h: &mut Harness, handles: &[&str]| {
        let prev = h.frame_seconds;
        h.frame_seconds = 0.15;
        for _ in 0..32 {
            let page = scenario::rect_of("dialog:page_body").unwrap();
            if handles
                .iter()
                .all(|name| scenario::handle_at(name).is_some_and(|at| page.shrink(solidcraft_theme::Tokens::get().space_16).contains(at)))
            {
                h.frame_seconds = prev;
                return;
            }
            h.call("ui.scroll", json!({"x":page.center().x,"y":page.center().y,"delta":-280}));
            for _ in 0..8 {
                h.frame();
                if handles
                    .iter()
                    .all(|name| scenario::handle_at(name).is_some_and(|at| page.shrink(solidcraft_theme::Tokens::get().space_16).contains(at)))
                {
                    h.frame_seconds = prev;
                    return;
                }
            }
        }
        h.frame_seconds = prev;
        panic!("preference controls were not revealed: {handles:?}");
    };
    reveal(&mut h, &["prefs:remember_stand_up"]);
    h.step(&json!({"click":{"handle":"prefs:remember_stand_up"}})).unwrap();
    assert!(!h.app.preferences.remember_stand_up);
    h.step(&json!({"click":{"handle":"prefs:remember_stand_up"}})).unwrap();
    assert!(h.app.preferences.remember_stand_up);
    reveal(&mut h, &["prefs:reuse_imports", "prefs:clear_imports"]);
    assert!(h.app.preferences.reuse_imports);
    h.step(&json!({"click":{"handle":"prefs:reuse_imports"}})).unwrap();
    assert!(!h.app.preferences.reuse_imports);
    h.step(&json!({"click":{"handle":"prefs:reuse_imports"}})).unwrap();
    assert!(h.app.preferences.reuse_imports);
    h.step(&json!({"click":{"handle":"prefs:clear_imports"}})).unwrap();
    let status = h.app.status.as_ref().map(|(text, _, error)| (text.clone(), *error));
    let (text, error) = status.expect("Clear sets a status");
    assert!(!error && text.starts_with("Cleared ") && text.ends_with(" cached imports"), "Clear reports what it removed: {text}");
    let digest = "a".repeat(64);
    h.app.preferences.stand_up_answers.remember(digest.clone(), Answer::Leave);
    h.step(&json!({"widget":"Forget remembered answers"})).unwrap();
    assert_eq!(h.app.preferences.stand_up_answers.get(&digest), None);
    let capture = |h: &mut Harness, name: &str, reset_ctx: bool| {
        h.ctx = egui::Context::default();
        solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
        for _ in 0..3 {
            raster::paint(h, &mut textures, vec![]);
        }
        for _ in 0..16 {
            let (Some(page), Some(at)) = (scenario::rect_of("dialog:page_body"), scenario::handle_at("prefs:clear_imports")) else { break };
            if page.contains(at) {
                break;
            }
            raster::paint(
                h,
                &mut textures,
                vec![
                    egui::Event::PointerMoved(page.center()),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -280.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    },
                ],
            );
            for _ in 0..8 {
                raster::paint(h, &mut textures, vec![]);
                if scenario::handle_at("prefs:clear_imports").is_some_and(|at| page.contains(at)) {
                    break;
                }
            }
        }
        let output = raster::paint(h, &mut textures, vec![]);
        raster::save_png(&raster::raster(h, &textures, output), &dir.join(name));
        if reset_ctx {
            // The raster pass keeps its own clock; the harness goes on with a fresh context, so its
            // later frames are not earlier than the ones the raster pass ran.
            h.ctx = egui::Context::default();
            solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
            solidcraft_theme::apply(&h.ctx);
        }
    };
    capture(&mut h, "preferences.png", true);
    h.call("ui.prefs", json!({"button":"ok", "stand_up_unknown":"ask"}));
    let path = dir.join("plate.step").to_string_lossy().to_string();
    h.app.run("solid.box", json!({"length":10,"width":40,"height":5})).unwrap();
    h.app.run("file.export", json!({"path":path})).unwrap();
    let text = std::fs::read_to_string(&path).unwrap().replace("'SolidCraft','SolidCraft'", "'SolidCraft','Example CAD'");
    std::fs::write(&path, text).unwrap();
    h.app.open_path_with(&path, &Default::default()).unwrap();
    assert!(h.app.stand_up.is_some());
    capture(&mut h, "first-offer.png", true);
    h.step(&json!({"click":{"handle":"stand_up:stand"}})).unwrap();
    let stood = solidcraft_engine::view::bounds(&h.app.session).unwrap();
    h.app.open_path_with(&path, &Default::default()).unwrap();
    assert!(h.app.stand_up.is_none());
    assert_eq!(solidcraft_engine::view::bounds(&h.app.session).unwrap(), stood);
    capture(&mut h, "reopened.png", false);
}

/// Nested assembly rows in the Browser tree respect `browser_indent_guides` and
/// `browser_color_tabs` independently in both Light and Dark themes (#27671).
#[test]
fn browser_nested_tree_renders_indent_guides_in_both_themes() {
    let previous = solidcraft_theme::is_dark();
    let shots_dir = std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS").map(std::path::PathBuf::from);
    if let Some(dir) = &shots_dir {
        std::fs::create_dir_all(dir).unwrap();
    }

    let build_assembly = |dark: bool, width: u32, height: u32, guides: bool, tabs: bool| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": width, "height": height}));
        h.call("ui.set", json!({"dark": dark}));
        h.call("ui.prefs", json!({"browser_indent_guides": guides, "browser_color_tabs": tabs}));
        h.app.ui.layout = LayoutMode::Floating;

        // Root body so the top-level Bodies folder has content.
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 6})).unwrap();

        // Depth 1: Housing -> Depth 2: Cover -> Depth 3: Mount (with bodies at each level).
        h.app.run("component.create", json!({"name": "Housing"})).unwrap();
        h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 10})).unwrap();

        h.app.run("component.create", json!({"name": "Cover"})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 15, "height": 4})).unwrap();

        h.app.run("component.create", json!({"name": "Mount"})).unwrap();
        h.app.run("solid.box", json!({"length": 8, "width": 8, "height": 6})).unwrap();

        // Sibling at depth 1: Bracket.
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("component.create", json!({"name": "Bracket"})).unwrap();
        h.app.run("solid.box", json!({"length": 15, "width": 10, "height": 8})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();

        h.frames(3);
        // Expand component branches so 4 levels of nesting are visible without selecting any row.
        for handle in ["fold:Housing:1", "fold:Cover:1", "fold:Mount:1"] {
            if let Some(at) = scenario::handle_at(handle) {
                h.step(&json!({"click": [at.x, at.y]})).unwrap();
            }
        }
        h.app.session.selection.clear();
        h.frames(3);
        h
    };

    enum Task {
        Prefs(bool, &'static str, u32, u32),
        Browser(bool),
    }
    let tasks = [
        Task::Browser(false),
        Task::Browser(true),
        Task::Prefs(false, "1280x720", 1280, 720),
        Task::Prefs(false, "small", 860, 580),
        Task::Prefs(true, "1280x720", 1280, 720),
        Task::Prefs(true, "small", 860, 580),
    ];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(tasks.len()).clamp(1, 8);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(task) = tasks.get(idx) else { break };
                            match *task {
                                Task::Prefs(dark, size_tag, width, height) => {
                                    let mode = if dark { "dark" } else { "light" };
                                    let mut h = Harness::new();
                                    h.app.home.open = false;
                                    h.call("ui.resize", json!({"width": width, "height": height}));
                                    h.call("ui.set", json!({"dark": dark}));
                                    h.call("ui.prefs", json!({"open": "Layout"}));
                                    h.frames(3);
                                    h.ctx = egui::Context::default();
                                    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
                                    solidcraft_theme::apply(&h.ctx);
                                    let size = egui::vec2(width as f32, height as f32);
                                    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
                                    for _ in 0..3 {
                                        raster::paint_at(&mut h, &mut textures, vec![], size);
                                    }
                                    let both_visible = || {
                                        let (Some(page), Some(a), Some(b)) = (
                                            scenario::rect_of("dialog:page_body"),
                                            scenario::handle_at("prefs:browser_indent_guides"),
                                            scenario::handle_at("prefs:browser_color_tabs"),
                                        ) else {
                                            return None;
                                        };
                                        let inner = page.shrink(solidcraft_theme::Tokens::get().space_16);
                                        Some((page, inner.contains(a) && inner.contains(b)))
                                    };
                                    for _ in 0..24 {
                                        let Some((page, visible)) = both_visible() else { break };
                                        if visible {
                                            break;
                                        }
                                        raster::paint_at(
                                            &mut h,
                                            &mut textures,
                                            vec![
                                                egui::Event::PointerMoved(page.center()),
                                                egui::Event::MouseWheel {
                                                    unit: egui::MouseWheelUnit::Point,
                                                    delta: egui::vec2(0.0, -280.0),
                                                    modifiers: egui::Modifiers::NONE,
                                                    phase: egui::TouchPhase::Move,
                                                    source: egui::MouseWheelSource::Unknown,
                                                },
                                            ],
                                            size,
                                        );
                                        for _ in 0..8 {
                                            raster::paint_at(&mut h, &mut textures, vec![], size);
                                            if both_visible().is_none_or(|(_, visible)| visible) {
                                                break;
                                            }
                                        }
                                    }
                                    assert!(
                                        scenario::handle_at("prefs:browser_indent_guides").is_some(),
                                        "{mode}-{size_tag}: indent guides checkbox drawn"
                                    );
                                    assert!(
                                        scenario::handle_at("prefs:browser_color_tabs").is_some(),
                                        "{mode}-{size_tag}: colour tabs checkbox drawn"
                                    );
                                    let output = raster::paint_at(&mut h, &mut textures, vec![], size);
                                    if let Some(dir) = &shots_dir {
                                        raster::raster(&mut h, &textures, output)
                                            .save(dir.join(format!("prefs-layout-{mode}-{size_tag}.png")))
                                            .unwrap();
                                    }
                                }
                                Task::Browser(dark) => {
                                    let mode = if dark { "dark" } else { "light" };
                                    // Build the 4-level assembly once per theme and sweep styles + window size.
                                    let mut h = build_assembly(dark, 1280, 720, false, false);
                                    h.ctx = egui::Context::default();
                                    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
                                    solidcraft_theme::apply(&h.ctx);
                                    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
                                    for (idx, (style_tag, width, height, guides, tabs)) in [
                                        ("default-1280x720", 1280u32, 720u32, false, false),
                                        ("lines-1280x720", 1280, 720, true, false),
                                        ("tabs-1280x720", 1280, 720, false, true),
                                        ("lines-and-tabs-1280x720", 1280, 720, true, true),
                                        ("lines-and-tabs-small", 860, 580, true, true),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    {
                                        h.app.preferences.browser_indent_guides = guides;
                                        h.app.preferences.browser_color_tabs = tabs;
                                        assert_eq!(h.app.preferences.browser_indent_guides, guides);
                                        assert_eq!(h.app.preferences.browser_color_tabs, tabs);
                                        let size = egui::vec2(width as f32, height as f32);
                                        for _ in 0..if idx == 0 { 3 } else { 2 } {
                                            raster::paint_at(&mut h, &mut textures, vec![], size);
                                        }
                                        let output = raster::paint_at(&mut h, &mut textures, vec![], size);
                                        assert!(scenario::handle_at("indent:Housing:1").is_some(), "{mode}-{style_tag}: Housing row drawn");
                                        assert!(scenario::handle_at("indent:Cover:1").is_some(), "{mode}-{style_tag}: Cover row drawn");
                                        if height >= 720 {
                                            assert!(scenario::handle_at("indent:Mount:1").is_some(), "{mode}-{style_tag}: Mount row drawn");
                                        }
                                        let browser_body = rect(panel(&h, "browser").body.unwrap());
                                        let mut guide_lines = 0usize;
                                        let mut color_tab_rects = 0usize;
                                        for clipped in &output.shapes {
                                            match &clipped.shape {
                                                egui::Shape::LineSegment { points: [a, b], .. }
                                                    if (a.x - b.x).abs() < 0.01
                                                        && (b.y - a.y).abs() > 10.0
                                                        && browser_body.contains(egui::pos2(a.x, (a.y + b.y) * 0.5)) =>
                                                {
                                                    guide_lines += 1;
                                                }
                                                egui::Shape::Rect(r)
                                                    if r.stroke.width == 0.0
                                                        && r.rect.width() >= 1.5
                                                        && r.rect.width() <= 3.0
                                                        && r.rect.height() >= 12.0
                                                        && r.rect.height() <= 17.0
                                                        && r.rect.left() > browser_body.left() + 12.0
                                                        && browser_body.contains(r.rect.center()) =>
                                                {
                                                    color_tab_rects += 1;
                                                }
                                                _ => {}
                                            }
                                        }
                                        assert_eq!(
                                            guide_lines > 0,
                                            guides,
                                            "{mode}-{style_tag}: expected guides={guides}, saw {guide_lines} vertical guide segments"
                                        );
                                        assert_eq!(
                                            color_tab_rects > 0,
                                            tabs,
                                            "{mode}-{style_tag}: expected tabs={tabs}, saw {color_tab_rects} vertical colour tabs"
                                        );
                                        if let Some(dir) = &shots_dir {
                                            let screenshot = raster::raster(&mut h, &textures, output);
                                            screenshot.save(dir.join(format!("browser-{style_tag}-{mode}.png"))).unwrap();
                                            if height >= 720 {
                                                let browser_rect = rect(panel(&h, "browser").body.unwrap()).union(rect(panel(&h, "browser").header));
                                                let bounds = browser_rect.intersect(Rect::from_min_size(
                                                    egui::Pos2::ZERO,
                                                    egui::vec2(screenshot.width() as f32, screenshot.height() as f32),
                                                ));
                                                if bounds.width() > 0.0 && bounds.height() > 0.0 {
                                                    image::imageops::crop_imm(
                                                        &screenshot,
                                                        bounds.left() as u32,
                                                        bounds.top() as u32,
                                                        bounds.width() as u32,
                                                        bounds.height() as u32,
                                                    )
                                                    .to_image()
                                                    .save(dir.join(format!("browser-{style_tag}-{mode}-crop.png")))
                                                    .unwrap();
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    })
                    .unwrap(),
            );
        }
        for handle in handles {
            handle.join().unwrap();
        }
    });
    solidcraft_theme::set_dark(previous);
}

#[test]
fn forms_tool_actions_stay_visible_while_settings_scroll() {
    fn open_tool(h: &mut Harness, handle: &str) {
        // Topology is under the card's More, after the primitive and refinement controls. Each
        // click waits for the Form's workers (`settle`): an answer landing between the frame that
        // drew a row and the click moves the rows, and on a loaded machine the click then misses.
        h.call("ui.resize", json!({"width":1280,"height":2200}));
        for _ in 0..4 {
            h.settle();
            if scenario::handle_at(handle).is_some() {
                break;
            }
            if scenario::handle_at("forms.prototype.topology_section").is_none() {
                h.step(&json!({"click":{"handle":"forms_card:more"}})).unwrap();
                h.settle();
            }
            h.step(&json!({"click":{"handle":"forms.prototype.topology_section"}})).unwrap();
        }
        h.settle();
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        assert!(h.app.session.forms_prototype.as_ref().unwrap().has_tool_preview(), "{handle}");
    }

    fn capture(h: &mut Harness, name: &str) {
        let Some(dir) = std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let original_context = std::mem::take(&mut h.ctx);
        let size = original_context.viewport_rect().size();
        h.ctx.memory_mut(|memory| *memory = original_context.memory(Clone::clone));
        solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut textures = HashMap::new();
        for _ in 0..8 {
            raster::paint_at(h, &mut textures, vec![], size);
        }
        let output = raster::paint_at(h, &mut textures, vec![], size);
        raster::raster(h, &textures, output).save(dir.join(name)).unwrap();
        h.ctx = original_context;
        h.frames(3);
    }

    // Form mode has one layout, the shared environment card.
    {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":4,"body_name":"Support"})).unwrap();
        h.app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[12,12,1],"segments":[2,2,1],"levels":0})).unwrap();
        let original = h.app.session.forms_prototype.as_ref().unwrap().definition();
        open_tool(&mut h, "forms_topology_match");
        for (width, height) in [(640, 480), (800, 600), (1280, 720)] {
            h.call("ui.resize", json!({"width":width,"height":height}));
            h.frames(2);
            capture(&mut h, &format!("forms-match-{width}x{height}.png"));
            let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, height as f32));
            let apply = scenario::handle_at("forms_tool_apply").unwrap();
            let cancel = scenario::handle_at("forms_tool_cancel").unwrap();
            assert!(screen.contains(apply) && screen.contains(cancel), "actions must be visible at {width}x{height}: {apply:?}, {cancel:?}");
            let body = scenario::rect_of("forms_tool_body").unwrap();
            for handle in ["forms_tool_apply", "forms_tool_cancel"] {
                let button = scenario::rect_of(handle).unwrap();
                assert!(screen.contains_rect(button) && body.bottom() <= button.top(), "{handle} at {button:?}, body {body:?}");
            }
            let first = scenario::handle_at("forms_match_body").unwrap();
            h.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":-600}));
            let prev = h.frame_seconds;
            h.frame_seconds = 0.2;
            h.frames(3);
            h.frame_seconds = prev;
            if height == 480 {
                assert!(scenario::handle_at("forms_match_body").unwrap().y < first.y, "settings must scroll");
            }
            assert_eq!(scenario::handle_at("forms_tool_apply"), Some(apply));
            assert_eq!(scenario::handle_at("forms_tool_cancel"), Some(cancel));
        }
        h.step(&json!({"click":{"handle":"forms_tool_cancel"}})).unwrap();
        assert!(!h.app.session.forms_prototype.as_ref().unwrap().has_tool_preview());
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), original);
        // Preview work can add its undo entry while open_tool advances frames.
        // Measure the original history before starting the tool, regardless of worker timing.
        let undo = h.app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        open_tool(&mut h, "forms_topology_thicken");
        h.call("ui.resize", json!({"width":640,"height":480}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.app.session.forms_prototype.as_ref().unwrap().has_tool_preview() {
            assert!(std::time::Instant::now() < deadline, "Thicken must produce an applicable preview");
            h.frames(2);
            h.step(&json!({"click":{"handle":"forms_tool_apply"}})).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let form = h.app.session.forms_prototype.as_ref().unwrap();
        assert_ne!(form.definition(), original);
        assert_eq!(form.inspect()["undo"].as_u64().unwrap(), undo + 1);
        capture(&mut h, "forms-thicken-applied.png");
        h.app.run("form.prototype.undo", json!({})).unwrap();
        assert_eq!(h.app.session.forms_prototype.as_ref().unwrap().definition(), original);
    }
}
