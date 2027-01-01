//! Layout checks over every toolbar command, headless (see `solidcraft_ui_egui::scenario`):
//! each command's dialog opens at the right edge within its width limits, and every window fits on screen.

use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::{Harness, check, rect_of};

/// Read the caption the start screen actually paints, then create the layout and compare its
/// saved settings. A custom file's contents are unknown until it is opened.
#[test]
fn first_sheet_caption_matches_the_preferred_template_and_projection() {
    use solidcraft_engine::doc::drawing::Units;
    use solidcraft_engine::geom::cell::Projection;
    use solidcraft_engine::geom::drawing_sheet::{Orientation, PaperSize, SheetSize};

    let mut source = Harness::new();
    source.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
    source
        .app
        .run(
            "drawing.create",
            json!({
                "template":"iso-a4-part", "first_sheet_paper":{"size":{"standard":"a4"},"orientation":"portrait"},
                "units":"in", "projection":"third"
            }),
        )
        .unwrap();
    let file = source.dir.join("fixture.scdwgt");
    source.app.run("drawing.template.save", json!({"path":file})).unwrap();

    let cases = [
        (false, "Standard view layout · fixture.scdwgt · First angle", 960, 640),
        (true, "Standard view layout · ISO A1 · First angle · Model units", 1280, 720),
    ];
    crate::support::run_parallel(&cases, |&(assembly, expected, width, height)| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        if assembly {
            h.app.run("component.create", json!({"name":"Bracket"})).unwrap();
            h.app.run("solid.box", json!({"length":12,"width":8,"height":3})).unwrap();
            h.app.run("component.activate", json!({"component":"root"})).unwrap();
        }
        let prefs = h.call(
            "ui.prefs",
            json!({
                "part_drawing_template": file, "assembly_drawing_template": "iso-a1-assembly", "default_projection": "first"
            }),
        );
        assert_eq!(prefs["ok"], true, "{prefs}");
        h.call("ui.resize", json!({"width":width,"height":height}));
        solidcraft_ui_egui::workspace::enter(&mut h.app, "drawing").unwrap();
        // Collect the first font atlas as well, so an optional screenshot has all its textures.
        h.ctx = egui::Context::default();
        solidcraft_ui_egui::fonts::setup_bundled_fonts(&h.ctx);
        let mut textures = std::collections::HashMap::new();
        let size = egui::vec2(width as f32, height as f32);
        for _ in 0..4 {
            crate::raster::paint_at(&mut h, &mut textures, Vec::new(), size);
        }
        let out = crate::raster::paint_at(&mut h, &mut textures, Vec::new(), size);
        let found = out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == expected));
        if let Some(dir) = std::env::var_os("SOLIDCRAFT_DRAWING_CAPTION_CAPTURE") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            crate::raster::raster(&mut h, &textures, out).save(dir.join(format!("drawing-start-{width}x{height}.png"))).unwrap();
        }
        assert!(found, "the sheet setup page should show {expected:?}");
        h.frames(4);
        h.step(&json!({"click":{"handle":"drawing:first:standard"}})).unwrap();
        let drawing = h.app.session.drawing("test").unwrap();
        assert_eq!(drawing.views.len(), 4);
        assert_eq!(drawing.projection, Projection::First);
        let (paper, orientation, units) = if assembly {
            (PaperSize::A1, Orientation::Landscape, Units::FollowModel)
        } else {
            (PaperSize::A4, Orientation::Portrait, Units::Fixed { unit: "in".into() })
        };
        assert_eq!(drawing.sheets[0].sheet.size, SheetSize::Standard(paper));
        assert_eq!(drawing.sheets[0].sheet.orientation, orientation);
        assert_eq!(drawing.units, units);
    });
}

/// A box body (its sketch finished) to give feature dialogs something to work on.
fn harness() -> Harness {
    let mut h = Harness::new();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10})),
    ] {
        h.call("engine.execute", json!({"command": id, "params": p}));
    }
    h.frames(3);
    h
}

/// These tests and the scenarios name English words, whatever the PC's language (#10297).
#[test]
fn the_harness_takes_english_as_the_system_language() {
    let h = Harness::new();
    assert_eq!(h.app.preferences.language, solidcraft_ui_text::SYSTEM);
    assert_eq!(solidcraft_ui_text::effective_language(&h.app.preferences.language), "en");
}

/// A window finds the commands of the families that live in crates of their own (`solid.cam` is in
/// crates/engine-cam). The UI crate doesn't install them, so this fails when the binary that
/// opens the window didn't.
#[test]
fn a_window_finds_a_command_of_a_family_in_its_own_crate() {
    let _h = harness();
    assert!(solidcraft_engine::find_command("solid.cam").is_some(), "solid.cam is not registered: the command families were not installed");
}

#[test]
fn every_dialog_opens_at_the_right_within_its_width_limits() {
    let specs: Vec<_> = solidcraft_engine_app::command_specs().into_iter().filter(|spec| !spec.tab.is_empty() && spec.tab != "SKETCH").collect();
    let seen = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(Vec::<String>::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(specs.len()).clamp(1, 8);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        let mut h = harness();
                        let mut clean_rev = h.app.session.revision;
                        let mut clean_sections = h.app.universal_panel_frame().map_or(0, |f| f.layout.sections.len());
                        let run_check = |h: &mut Harness, spec_id: &str| -> (bool, Vec<String>) {
                            h.app.start(spec_id);
                            let opened = h.app.dialog.is_some()
                                || h.app.params.is_some()
                                || h.app.design_properties.is_some()
                                || h.app.sketch_report.is_some()
                                || h.app.design_report.is_some()
                                || h.app.bom.is_some()
                                || h.app.menu.props.is_some()
                                || h.app.prefs_window.shell.open
                                || h.app.keymap.open
                                || h.app.help.about
                                || h.app.ui.palette_open
                                || h.app.tool.is_some()
                                || h.app.session.active_sketch.is_some()
                                || spec_id == "material.properties.validate";
                            h.frames(if opened { 4 } else { 1 });
                            if !opened && h.ctx.memory(|m| m.areas().visible_layer_ids().into_iter().any(|l| l.order == egui::Order::Middle)) {
                                h.frames(3);
                            }
                            let mut errs = Vec::new();
                            let had_dialog = h.app.dialog.is_some();
                            if had_dialog {
                                // Wide cards use the kit's bounded table/timeline width. A motion study with no key
                                // yet has no table and is a card wide (#31525).
                                let w = rect_of("dialog:outer").map_or(0.0, |r| r.width());
                                let limits = if matches!(spec_id, "config.table" | "config.configure") {
                                    let width = solidcraft_theme::Tokens::get().form_card_width * 3.0;
                                    json!({"min":width - 4.0,"max":width + 2.0})
                                } else if w > 400.0 {
                                    json!({"min":480,"max":562})
                                } else {
                                    json!({"min":260,"max":382})
                                };
                                if let Err(e) = check(h, &json!({ "dialog_docked": limits })) {
                                    errs.push(format!("{spec_id}: {e}"));
                                }
                            }
                            if let Err(e) = check(h, &json!({"windows_fit": {"max_width": 900}})) {
                                errs.push(format!("{spec_id}: {e}"));
                            }
                            (had_dialog, errs)
                        };
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(spec) = specs.get(idx) else { break };
                            let (mut had_dialog, mut local_bad) = run_check(&mut h, spec.id);
                            if !local_bad.is_empty() {
                                // Re-verify on a fresh harness so leftover palette/panel state from
                                // an earlier command cannot cause a false failure, while any real
                                // layout failure still fails identically.
                                h = harness();
                                clean_rev = h.app.session.revision;
                                clean_sections = h.app.universal_panel_frame().map_or(0, |f| f.layout.sections.len());
                                (had_dialog, local_bad) = run_check(&mut h, spec.id);
                            }
                            if had_dialog {
                                seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            }
                            if !local_bad.is_empty() {
                                bad.lock().unwrap().extend(local_bad);
                            }
                            let had_overlay = had_dialog
                                || h.app.params.is_some()
                                || h.app.design_properties.is_some()
                                || h.app.sketch_report.is_some()
                                || h.app.design_report.is_some()
                                || h.app.bom.is_some()
                                || h.app.menu.props.is_some()
                                || h.app.tool.is_some()
                                || h.app.session.active_sketch.is_some()
                                || h.app.prefs_window.shell.open
                                || h.app.keymap.open
                                || h.app.help.about
                                || h.app.ui.palette_open
                                || spec.id == "material.properties.validate";
                            h.app.dialog = None;
                            h.app.params = None;
                            h.app.design_properties = None;
                            h.app.sketch_report = None;
                            h.app.design_report = None;
                            h.app.bom = None;
                            h.app.menu.props = None;
                            if spec.id == "material.properties.validate" {
                                let _ = h.step(&json!({"click":{"handle":"dialog:close"}}));
                            }
                            h.app.tool = None;
                            h.app.prefs_window.shell.open = false;
                            h.app.keymap.open = false;
                            h.app.help.about = false;
                            h.app.ui.palette_open = false;
                            if h.app.session.active_sketch.is_some() {
                                h.app.finish_sketch();
                            }
                            if had_overlay {
                                h.frames(1);
                                h.ctx.memory_mut(|m| m.reset_areas());
                            }
                            let has_leftover_window =
                                h.ctx.memory(|m| m.areas().visible_layer_ids().into_iter().any(|l| l.order == egui::Order::Middle));
                            let cur_sections = h.app.universal_panel_frame().map_or(0, |f| f.layout.sections.len());
                            if h.app.session.revision != clean_rev
                                || solidcraft_ui_egui::workspace::current_workspace(&h.app) != "design"
                                || h.app.home.open
                                || h.app.agent_chat.open
                                || cur_sections != clean_sections
                                || rect_of("sketch_palette:options").is_some()
                                || has_leftover_window
                            {
                                h = harness();
                                clean_rev = h.app.session.revision;
                                clean_sections = h.app.universal_panel_frame().map_or(0, |f| f.layout.sections.len());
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
    let seen = seen.load(std::sync::atomic::Ordering::Relaxed);
    let bad = bad.into_inner().unwrap();
    assert!(seen > 20, "only {seen} commands opened a dialog");
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn sheet_border_margins_apply_in_sheet_settings_at_both_window_sizes() {
    use solidcraft_engine::geom::drawing_sheet::{DrawingBorderProfile, FILING_MARGIN_MM, Margins};
    use solidcraft_ui_egui::{fonts, workspace};

    fn click(h: &mut Harness, name: &str) {
        h.step(&json!({"click": {"handle": name}})).unwrap();
        h.frames(1);
    }

    fn open_editor(h: &mut Harness) {
        for _ in 0..20 {
            let at = rect_of("drawing:margins:edit").unwrap().center();
            let viewport = rect_of("drawing:margins:viewport").unwrap().shrink(4.0);
            if viewport.contains(at) {
                click(h, "drawing:margins:edit");
                assert!(rect_of("drawing:margins:left").is_some(), "the sheet's editor opens");
                return;
            }
            let delta = if at.y < viewport.top() { 240 } else { -240 };
            h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":delta}));
            let prev = h.frame_seconds;
            h.frame_seconds = 0.25;
            for _ in 0..32 {
                h.frame();
                if !h.ctx.input(|input| input.is_scrolling()) {
                    break;
                }
            }
            h.frame_seconds = prev;
        }
        panic!("the border margin editor cannot be reached in Sheet Settings");
    }

    fn fill(h: &mut Harness, name: &str, value: &str) {
        click(h, name);
        h.step(&json!({"key":"A", "cmd":true})).unwrap();
        h.step(&json!({"text":value})).unwrap();
        h.frames(1);
    }

    fn border(h: &Harness) -> DrawingBorderProfile {
        h.app.session.drawing("drawing.inspect").unwrap().sheets[0].border.unwrap()
    }

    fn screenshot(h: &mut Harness, size: egui::Vec2) -> image::RgbaImage {
        // The rasteriser receives the font atlas along with the first frame's textures.
        h.ctx = egui::Context::default();
        fonts::setup_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut textures = std::collections::HashMap::new();
        for _ in 0..6 {
            crate::raster::paint_at(h, &mut textures, vec![], size);
        }
        let output = crate::raster::paint_at(h, &mut textures, vec![], size);
        let capture = crate::raster::raster(h, &textures, output);
        h.ctx = egui::Context::default();
        fonts::setup_fonts(&h.ctx);
        h.ctx.enable_accesskit();
        solidcraft_theme::apply(&h.ctx);
        h.frames(4);
        capture
    }

    let run_size = |width: u32, height: u32| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.drawing_sheets_visibility = "multiple".into();
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.run("solid.box", json!({"length":100,"width":80,"height":20,"body_name":"Plate"})).unwrap();
        h.app.run("drawing.create", json!({"name":"Mounting plate","standard_views":true})).unwrap();
        workspace::enter(&mut h.app, "drawing").unwrap();
        h.frames(2);
        h.settle();
        h.step(&json!({"start":"drawing.sheet.set"})).unwrap();
        h.frames(2);
        open_editor(&mut h);
        let size = egui::vec2(width as f32, height as f32);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        for name in ["left", "right", "top", "bottom", "filing", "apply", "ok", "cancel"] {
            assert!(screen.contains_rect(rect_of(&format!("drawing:margins:{name}")).unwrap()), "{name} must fit at {size:?}");
        }
        let capture_dir = std::env::var_os("SOLIDCRAFT_SHEET_MARGIN_CAPTURE").map(std::path::PathBuf::from);
        let before = capture_dir.as_ref().map(|_| screenshot(&mut h, size));
        let initial = border(&h);
        fill(&mut h, "drawing:margins:left", "36.75");
        fill(&mut h, "drawing:margins:right", "25");
        fill(&mut h, "drawing:margins:bottom", "20");
        assert_eq!(border(&h), initial, "typing does not change the sheet");
        h.app.run("drawing.sheet.set", json!({"sheet":"Sheet 1","margins":{"top_mm":22.5},"dpi":144})).unwrap();
        h.frames(3);
        let steps = h.app.session.undo.len();
        click(&mut h, "drawing:margins:apply");
        let applied = DrawingBorderProfile { margins: Margins { left_mm: 36.75, right_mm: 25.0, top_mm: 22.5, bottom_mm: 20.0 }, ..initial };
        assert_eq!(border(&h), applied, "Apply keeps the external top margin, grid, labels, marks and line widths");
        assert_eq!(h.app.session.drawing("drawing.inspect").unwrap().sheets[0].dpi, 144.0);
        assert_eq!(h.app.session.undo.len(), steps + 1);
        if let (Some(dir), Some(before)) = (capture_dir, before) {
            let after = screenshot(&mut h, size);
            let mut pair = image::RgbaImage::new(before.width() + after.width(), before.height());
            image::imageops::replace(&mut pair, &before, 0, 0);
            image::imageops::replace(&mut pair, &after, i64::from(before.width()), 0);
            std::fs::create_dir_all(&dir).unwrap();
            pair.save(dir.join(format!("sheet-border-margins-{width}x{height}.png"))).unwrap();
        }

        fill(&mut h, "drawing:margins:top", "-5");
        click(&mut h, "drawing:margins:apply");
        assert_eq!(border(&h), applied, "an invalid margin cannot be applied");
        fill(&mut h, "drawing:margins:top", "27");
        fill(&mut h, "drawing:margins:left", "43.125");
        click(&mut h, "drawing:margins:filing");
        click(&mut h, "drawing:margins:ok");
        let filed = border(&h);
        assert!(filed.filing_margin);
        assert_eq!(filed.margins.left_mm, 43.125, "the typed left margin is kept behind the filing override");
        assert_eq!(filed.laid_out_margins().left_mm, FILING_MARGIN_MM);
        assert_eq!(filed.margins.top_mm, 27.0);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(border(&h), applied);
        h.app.run("edit.redo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(border(&h), filed);
        open_editor(&mut h);
        click(&mut h, "drawing:margins:filing");
        fill(&mut h, "drawing:margins:left", "72");
        click(&mut h, "drawing:margins:cancel");
        assert_eq!(border(&h), filed, "Cancel discards both edits");
        open_editor(&mut h);
        click(&mut h, "drawing:margins:filing");
        fill(&mut h, "drawing:margins:left", "5001");
        click(&mut h, "drawing:margins:filing");
        fill(&mut h, "drawing:margins:bottom", "24");
        click(&mut h, "drawing:margins:ok");
        assert_eq!(
            border(&h),
            DrawingBorderProfile { margins: Margins { bottom_mm: 24.0, ..filed.margins }, ..filed },
            "turning filing back on discards an out-of-range left entry and permits other edits"
        );
        // A top margin of two fifths of the paper (its centre stays inside the border) leaves views outside:
        // the command says how many.
        let height = h.app.run("drawing.inspect", json!({})).unwrap()["sheets"][0]["size_mm"][1].as_f64().unwrap();
        let top = (height * 0.4).round();
        let reply = h.app.run("drawing.sheet.set", json!({"sheet":"Sheet 1","margins":{"top_mm":top}})).unwrap();
        let outside = reply["outside"].as_array().map_or(0, Vec::len);
        assert!(outside > 0, "{reply}");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        open_editor(&mut h);
        fill(&mut h, "drawing:margins:top", &top.to_string());
        click(&mut h, "drawing:margins:apply");
        assert_eq!(border(&h).margins.top_mm, top);
        let notice = format!("Views outside the drawing area ({outside})");
        assert!(rect_of("drawing:margins:left").is_some(), "Apply keeps the editor open");
        assert!(h.widget(&notice).is_some(), "the open editor names the views Apply left outside the border");
        click(&mut h, "drawing:margins:cancel");
        assert!(rect_of("drawing:margins:left").is_none(), "Cancel closes the editor");
        assert!(h.widget(&notice).is_some(), "Sheet Settings still names them once the editor closes");
        h.app
            .session
            .edit_drawing("drawing.sheet.set", |drawing| {
                let sheet = std::sync::Arc::make_mut(&mut drawing.sheets[0]);
                sheet.set_title_block(None);
                sheet.border = None;
                Ok(())
            })
            .unwrap();
        h.frames(2);
        assert!(rect_of("drawing:margins:edit").is_none(), "a borderless sheet has no margins to edit");
    };
    std::thread::scope(|scope| {
        let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, || run_size(960, 640)).unwrap();
        run_size(1280, 720);
        h.join().unwrap();
    });
}

/// Windows that are not command dialogs: each fits on screen.
#[test]
fn other_windows_fit_on_screen() {
    let mut bad = Vec::new();
    let opens: [(&str, Value); 3] = [("ui.help", json!({"item": "about"})), ("ui.key", json!({"key": "S"})), ("ui.prefs", json!({"open": true}))];
    for (m, p) in opens {
        let mut h = harness();
        h.call(m, p.clone());
        h.frames(4);
        if let Err(e) = check(&mut h, &json!({"windows_fit": {"max_width": 900}})) {
            bad.push(format!("{m} {p}: {e}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The docked ribbon reserves the same space in both themes and at narrow widths. The
/// existing panel menus and S box remain usable through the new painted hit targets.
#[test]
fn docked_ribbon_geometry_and_search() {
    use solidcraft_ui_egui::{scenario::handle_at, toolbar};
    let run_theme = |theme: &str| {
        let mut h = harness();
        h.call("ui.set", json!({"layout":"docked"}));
        h.app.preferences.theme = theme.into();
        let settle_anim = |h: &mut Harness| {
            let prev = h.frame_seconds;
            h.frame_seconds = 0.25;
            h.frames(2);
            h.frame_seconds = prev;
        };
        for width in [1600.0, 640.0, 320.0] {
            h.call("ui.resize", json!({"width":width,"height":1000}));
            h.frames(2);
            let ribbon = rect_of("toolbar").unwrap();
            let workspace = rect_of("ribbon:workspace").unwrap();
            let search = rect_of("ribbon:search").unwrap();
            assert_eq!(ribbon.top(), toolbar::APP_BAR_HEIGHT);
            assert_eq!(ribbon.height(), 117.0);
            assert_eq!(ribbon.width(), width);
            assert_eq!(workspace.width(), 88.0);
            assert_eq!(workspace.top(), ribbon.top());
            assert_eq!(workspace.bottom(), ribbon.bottom() - 1.0);
            assert_eq!(toolbar::TAB_ROW_HEIGHT, 30.0);
            assert_eq!(search.height(), 22.0);
            assert_eq!(search.top(), ribbon.top() + 4.0);
            assert_eq!(search.right(), ribbon.right() - 4.0);
            assert_eq!(search.center().y, ribbon.top() + 15.0);
            let t = solidcraft_theme::Tokens::get();
            let (hint_width, key_width) = h.ctx.fonts_mut(|fonts| {
                (
                    fonts
                        .layout_no_wrap(
                            solidcraft_ui_text::tr_label("Search commands").to_owned(),
                            egui::FontId::proportional(t.font_button),
                            t.form_dim,
                        )
                        .size()
                        .x,
                    fonts.layout_no_wrap("S".to_owned(), egui::FontId::monospace(t.font_small), t.form_dim).size().x,
                )
            });
            // Two outer paddings, two item gaps, and total keycap padding: the shared pill
            // padding (`space_10`) applies closed too, as in every other search field (#22642).
            // In a window smaller than the full layout (960) the tabs need the field's room, and it
            // folds to its magnifier.
            let whole = (hint_width + key_width + t.space_16 + t.space_4 * 4.0 + t.space_10 + t.space_2).ceil();
            let folded = solidcraft_ui_kit::CommandSearch::compact_width(search.height());
            assert_eq!(search.width(), if width < 960.0 { folded } else { whole }, "{width}");
            assert!(ribbon.contains_rect(search));
            assert!(search.left() > workspace.right());
            assert!(h.app.viewport.rect.unwrap().top() < ribbon.bottom(), "the ribbon overlays the viewport");
            h.step(&json!({"click":{"handle":"ribbon:search"}})).unwrap();
            assert!(h.app.ui.palette_open);
            settle_anim(&mut h);
            let field = rect_of("ribbon:search").unwrap();
            assert_eq!(field.width(), 520.0_f32.min(width - 8.0));
            assert_eq!(field.height(), 40.0);
            assert_eq!(field.right(), search.right());
            assert_eq!(Some(field), rect_of("shortcut:search"));
            assert_eq!(Some(field), rect_of("palette:search"));
            let popup = rect_of("ribbon:search_popup").unwrap();
            assert_eq!(popup.top(), field.bottom() + solidcraft_theme::Tokens::get().space_6);
            assert_eq!(popup.x_range(), field.x_range());
            assert!(popup.top() >= search.bottom());
            assert!(popup.left() <= search.left());
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(!h.app.ui.palette_open);
            settle_anim(&mut h);
            assert_eq!(rect_of("ribbon:search").unwrap(), search);
            h.step(&json!({"key":"S"})).unwrap();
            assert!(h.app.ui.palette_open);
            settle_anim(&mut h);
            assert_eq!(rect_of("ribbon:search_popup").unwrap().min, popup.min);
            h.step(&json!({"key":"Escape"})).unwrap();
            settle_anim(&mut h);
        }
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.frames(2);
        let button = rect_of("button:solid.extrude").unwrap();
        assert_eq!(button.height(), 60.0);
        assert!(button.width() >= 54.0);
        let section = rect_of("ribbon:section:MODEL:CREATE").unwrap();
        assert_eq!(section.height(), 20.0);
        assert!(section.top() > button.bottom());
        assert_eq!(section.bottom(), rect_of("toolbar").unwrap().bottom() - 4.0);
        assert_eq!(handle_at("panel:MODEL:CREATE"), handle_at("ribbon:section:MODEL:CREATE"));
        h.step(&json!({"click":{"handle":"ribbon:section:MODEL:CREATE"}})).unwrap();
        assert!(rect_of("toolbar_dropdown").is_some());
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"ribbon:workspace"}})).unwrap();
        assert!(h.app.viewport.context_menu.is_some());
    };
    std::thread::scope(|scope| {
        let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, || run_theme("dark")).unwrap();
        run_theme("light");
        h.join().unwrap();
    });
}

#[test]
fn finish_sketch_stays_at_the_right_when_groups_collapse() {
    use solidcraft_ui_egui::scenario::{count_of, handle_at};
    for layout in ["docked", "floating"] {
        let mut h = Harness::new();
        h.call("ui.set", json!({"layout":layout}));
        h.call("engine.execute", json!({"command":"sketch.create","params":{"plane":"XY"}}));
        for width in [1600.0, 640.0, 320.0] {
            h.call("ui.resize", json!({"width":width,"height":1000}));
            h.frames(5);
            let ribbon = rect_of("toolbar").unwrap();
            let exit = rect_of("ribbon:section:SKETCH:FINISH SKETCH").unwrap();
            let finish = rect_of("button:sketch.finish").unwrap();
            // Finish follows the last sketch panel; once panels spill into the » menu it sits at
            // the right end, after it.
            if count_of("toolbar_more").unwrap_or(0.0) > 0.0 {
                assert_eq!(exit.right(), ribbon.right() - 4.0, "{layout} at {width}");
            } else {
                assert!(exit.right() <= ribbon.right() - 4.0, "{layout} at {width}");
                let last = rect_of("panel:SKETCH:CONFIGURE").or_else(|| rect_of("panel:SKETCH:REFERENCE")).unwrap();
                let group = rect_of("panel:SKETCH:FINISH SKETCH").unwrap();
                assert!(group.left() - last.right() < 16.0, "{layout} at {width}: Finish follows the last panel");
            }
            assert!(ribbon.contains_rect(finish));
            assert!(finish.bottom() < exit.top());
            assert!(handle_at("tab:SKETCH").is_some(), "the selected contextual tab scrolls into view");
        }
        h.step(&json!({"click":{"handle":"button:sketch.finish"}})).unwrap();
        assert!(h.app.session.active_sketch.is_none());
    }
}

/// Pick the rectangle of a real image, move the placement on paper, then delete and undo it.
#[test]
fn a_placed_sheet_image_can_be_picked_dragged_deleted_and_restored() {
    std::thread::scope(|scope| {
        let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, || placed_sheet_image_interactions(960, 640)).unwrap();
        placed_sheet_image_interactions(1280, 720);
        h.join().unwrap();
    });
}

fn placed_sheet_image_interactions(width: u32, height: u32) {
    use solidcraft_engine::{Sel, doc::ids};
    use solidcraft_ui_egui::{drawing_sheet_page, fonts, workspace};

    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":width,"height":height}));
    let file = h.dir.join("inspection.png");
    image::RgbImage::from_pixel(60, 40, image::Rgb([41, 98, 134])).save(&file).unwrap();
    h.app.run("solid.box", json!({"length":80,"width":50,"height":30})).unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","position_mm":[120,165],"scale":"1:1"})).unwrap();
    let initial = [200.0, 130.0, 260.0, 170.0];
    let made = h.app.run("drawing.image.add", json!({"sheet":"Sheet 1","rect_mm":initial,"file":file})).unwrap();
    let image = ids::decode(made["image"].as_str().unwrap()).unwrap();
    let drawing = h.app.session.drawing("test").unwrap().id;
    let read = |h: &Harness| h.app.session.drawing("test").unwrap().sheet_images.by_id(image).map(|p| p.rect_mm);
    workspace::enter(&mut h.app, "drawing").unwrap();
    // Keep every texture update from the real sheet for the optional review pictures.
    h.ctx = egui::Context::default();
    fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    h.ctx.enable_accesskit();
    let size = egui::vec2(width as f32, height as f32);
    let image_ready = |page: &Value| {
        page["pictures"].as_array().is_some_and(|pictures| {
            pictures.iter().any(|picture| {
                picture["source"].as_u64() == Some(image)
                    && picture["shown"] == "pixels"
                    && picture["tiles"].as_u64().is_some_and(|tiles| tiles > 0)
                    && picture["stale"] == false
                    && picture["why"].is_null()
            })
        })
    };
    let mut textures = std::collections::HashMap::new();
    let mut frame = |h: &mut Harness, events, picture: Option<&str>| {
        let mut out = crate::raster::paint_at(h, &mut textures, events, size);
        // Both evidence states require the placed image's pixels, including after its grid moves.
        if picture.is_some() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                let page = drawing_sheet_page::inspect(&h.app);
                if image_ready(&page) {
                    break;
                }
                assert!(std::time::Instant::now() < deadline, "the image pixels did not become ready: {page}");
                std::thread::yield_now();
                out = crate::raster::paint_at(h, &mut textures, vec![], size);
            }
        }
        if let (Some(name), Some(dir)) = (picture, std::env::var_os("SOLIDCRAFT_SHEET_IMAGE_CAPTURE")) {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            crate::raster::raster(h, &textures, out).save(dir.join(format!("{name}-{width}x{height}.png"))).unwrap();
        }
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        frame(&mut h, vec![], None);
        let page = drawing_sheet_page::inspect(&h.app);
        if page["working"] == false
            && page["views"][0]["status"] == "drawn"
            && page["views"][0]["out_of_date"] == false
            && image_ready(&page)
            && rect_of("sheet:paper").is_some()
        {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the native sheet did not finish drawing: {page}");
        std::thread::yield_now();
    }
    let paper = rect_of("sheet:paper").unwrap();
    let mm = h.app.session.drawing("test").unwrap().sheets[0].sheet.size_mm().unwrap();
    let screen = |x: f64, y: f64| egui::pos2(paper.left() + paper.width() * (x / mm.x) as f32, paper.bottom() - paper.height() * (y / mm.y) as f32);
    let from = screen(230.0, 150.0);
    let to = screen(270.0, 180.0);
    frame(&mut h, vec![], Some("before-selection"));
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    frame(&mut h, vec![egui::Event::PointerMoved(from)], None);
    assert_eq!(drawing_sheet_page::inspect(&h.app)["hover"]["object"], made["image"], "hover identifies the placement");
    frame(&mut h, vec![button(from, true)], None);
    frame(&mut h, vec![button(from, false)], None);
    let picked = [Sel::Drawing { drawing, object: image }];
    assert_eq!(h.app.session.selection.as_slice(), picked);
    let undo = h.app.session.undo.len();
    frame(&mut h, vec![button(from, true)], None);
    frame(&mut h, vec![egui::Event::PointerMoved(from.lerp(to, 0.5))], None);
    frame(&mut h, vec![egui::Event::PointerMoved(to)], None);
    frame(&mut h, vec![button(to, false)], None);
    let moved = read(&h).unwrap();
    for (got, expected) in moved.into_iter().zip([240.0, 160.0, 300.0, 200.0]) {
        assert!((got - expected).abs() < 0.1, "the whole rectangle follows the 40 × 30 mm drag: {moved:?}");
    }
    assert_eq!(h.app.session.undo.len(), undo + 1);
    frame(&mut h, vec![], Some("after-drag"));
    assert_eq!(drawing_sheet_page::inspect(&h.app)["hover"]["object"], made["image"]);
    h.step(&json!({"key":"Delete"})).unwrap();
    h.settle();
    assert_eq!(read(&h), None);
    assert_eq!(h.app.session.undo.len(), undo + 2);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(read(&h), Some(moved), "undo Delete restores the moved image");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(read(&h), Some(initial), "undo the drag restores its original rectangle");
}
