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

    for (assembly, expected, width, height) in [
        (false, "Standard view layout · fixture.scdwgt · First angle", 960, 640),
        (true, "Standard view layout · ISO A1 · First angle · Model units", 1280, 720),
    ] {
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
    }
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

#[test]
fn every_dialog_opens_at_the_right_within_its_width_limits() {
    let mut bad = Vec::new();
    let mut seen = 0;
    for spec in solidcraft_engine_app::command_specs() {
        if spec.tab.is_empty() || spec.tab == "SKETCH" {
            continue;
        }
        let mut h = harness();
        h.call("ui.start", json!({"command": spec.id}));
        h.frames(4);
        if h.app.dialog.is_some() {
            seen += 1;
            // Wide cards use the kit's bounded table/timeline width. A motion study with no key
            // yet has no table and is a card wide (#31525).
            let w = rect_of("dialog:outer").map_or(0.0, |r| r.width());
            let limits = if matches!(spec.id, "config.table" | "config.configure") {
                let width = solidcraft_theme::Tokens::get().form_card_width * 3.0;
                json!({"min":width - 4.0,"max":width + 2.0})
            } else if w > 400.0 {
                json!({"min":480,"max":562})
            } else {
                json!({"min":260,"max":382})
            };
            if let Err(e) = check(&mut h, &json!({ "dialog_docked": limits })) {
                bad.push(format!("{}: {e}", spec.id));
            }
        }
        if let Err(e) = check(&mut h, &json!({"windows_fit": {"max_width": 900}})) {
            bad.push(format!("{}: {e}", spec.id));
        }
    }
    assert!(seen > 20, "only {seen} commands opened a dialog");
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn sheet_border_margins_apply_in_sheet_settings_at_both_window_sizes() {
    use solidcraft_engine::geom::drawing_sheet::{DrawingBorderProfile, FILING_MARGIN_MM, Margins};
    use solidcraft_ui_egui::{fonts, workspace};

    fn click(h: &mut Harness, name: &str) {
        h.step(&json!({"click": {"handle": name}})).unwrap();
        h.frames(3);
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
            let delta = if at.y < viewport.top() { 100 } else { -100 };
            h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":delta}));
            for _ in 0..120 {
                h.frame();
                if !h.ctx.input(|input| input.is_scrolling()) {
                    break;
                }
            }
        }
        panic!("the border margin editor cannot be reached in Sheet Settings");
    }

    fn fill(h: &mut Harness, name: &str, value: &str) {
        click(h, name);
        h.step(&json!({"key":"A", "cmd":true})).unwrap();
        h.step(&json!({"text":value})).unwrap();
        h.frames(2);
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

    for (width, height) in [(1280, 720), (960, 640)] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.drawing_sheets_visibility = "multiple".into();
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.app.run("solid.box", json!({"length":100,"width":80,"height":20,"body_name":"Plate"})).unwrap();
        h.app.run("drawing.create", json!({"name":"Mounting plate","standard_views":true})).unwrap();
        workspace::enter(&mut h.app, "drawing").unwrap();
        h.frames(4);
        h.settle();
        h.step(&json!({"start":"drawing.sheet.set"})).unwrap();
        h.frames(4);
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
        h.frames(4);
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
        h.frames(4);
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
        h.frames(4);
        assert!(rect_of("drawing:margins:edit").is_none(), "a borderless sheet has no margins to edit");
    }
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
    for theme in ["light", "dark"] {
        let mut h = harness();
        h.call("ui.set", json!({"layout":"docked"}));
        h.app.preferences.theme = theme.into();
        for width in [1600.0, 640.0, 320.0] {
            h.call("ui.resize", json!({"width":width,"height":1000}));
            h.frames(4);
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
            assert_eq!(search.width(), (hint_width + key_width + t.space_16 + t.space_4 * 4.0 + t.space_10 + t.space_2).ceil());
            assert!(ribbon.contains_rect(search));
            assert!(search.left() > workspace.right());
            assert!(h.app.viewport.rect.unwrap().top() < ribbon.bottom(), "the ribbon overlays the viewport");
            h.step(&json!({"click":{"handle":"ribbon:search"}})).unwrap();
            assert!(h.app.ui.palette_open);
            h.frames(10);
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
            h.frames(10);
            assert_eq!(rect_of("ribbon:search").unwrap(), search);
            h.step(&json!({"key":"S"})).unwrap();
            assert!(h.app.ui.palette_open);
            h.frames(10);
            assert_eq!(rect_of("ribbon:search_popup").unwrap().min, popup.min);
            h.step(&json!({"key":"Escape"})).unwrap();
            h.frames(10);
        }
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.frames(4);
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
    }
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
    for (width, height) in [(1280, 720), (960, 640)] {
        placed_sheet_image_interactions(width, height);
    }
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

/// Native iPad layout contracts: logical points, system safe areas and the same content scope
/// as the host. Input dispatch, commands, layout and hit targets remain the production paths.
mod ipad {
    use super::*;
    use egui::{Pos2, Rect, Vec2, vec2};
    use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Source};

    // Representative mini, 11-inch and 13-inch logical sizes, in both orientations.
    const SIZES: [(f32, f32); 6] = [(744.0, 1133.0), (1133.0, 744.0), (834.0, 1194.0), (1194.0, 834.0), (1032.0, 1376.0), (1376.0, 1032.0)];

    struct Ipad {
        h: Harness,
        size: Vec2,
        bottom: f32,
    }

    impl Ipad {
        fn new(width: f32, height: f32) -> Self {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.preferences.tablet_layout = true;
            h.app.set_ui_host(solidcraft_ui_egui::UiHost::Touch);
            h.app.ui.show_browser = false;
            h.app.ui.show_timeline = false;
            h.app.preferences.pencil_mode = true;
            h.app.preferences.touchscreen_navigation = true;
            h.app.preferences.ribbon_tabs_only = false;
            h.app.preferences.language = "de".into();
            let mut ipad = Self { h, size: vec2(width, height), bottom: 20.0 };
            ipad.frames(5);
            ipad
        }

        fn frame(&mut self, events: Vec<egui::Event>, input: PointerFrame) {
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { top: 24.0, bottom: self.bottom, ..Default::default() })),
                time: Some(self.h.ctx.input(|input| input.time) + 1.0 / 60.0),
                events,
                ..Default::default()
            };
            self.h.app.raw_input_hook_with_input(&self.h.ctx, &mut raw, input);
            let mut out = self.h.ctx.run_ui(raw, |ui| {
                self.h.app.logic(ui.ctx());
                let content = ui.ctx().content_rect();
                ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                    ui.set_clip_rect(content);
                    self.h.app.ui(ui);
                });
            });
            out.textures_delta.clear();
            self.h.output = out.platform_output;
            self.h.shapes = out.shapes;
        }

        fn frames(&mut self, count: usize) {
            for _ in 0..count {
                self.frame(Vec::new(), PointerFrame { native_touch_pointer: true, ..Default::default() });
            }
        }

        fn resize(&mut self, width: f32, height: f32) {
            self.size = vec2(width, height);
            self.frames(5);
        }

        fn target(&self, handle: &str) -> Rect {
            let rect = rect_of(handle).unwrap_or_else(|| panic!("missing {handle} at {:?}", self.size));
            assert!(self.h.ctx.content_rect().contains_rect(rect), "{handle} is clipped at {:?}: {rect:?}", self.size);
            assert!(rect.width() >= 48.0 && rect.height() >= 48.0, "{handle} is not a 48 pt touch target: {rect:?}");
            rect
        }

        fn tap(&mut self, handle: &str) {
            self.tap_at(self.target(handle).center());
        }

        fn tap_at(&mut self, pos: Pos2) {
            for (phase, native_phase, pressed) in [(egui::TouchPhase::Start, Phase::Down, true), (egui::TouchPhase::End, Phase::Up, false)] {
                let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
                input.push(PointerEvent::new(Source::Touch, 1, native_phase, pos, 0.0));
                input.note_touch_source(egui::TouchId(1), Source::Touch);
                let mut events = vec![egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None }];
                if pressed {
                    events.push(egui::Event::PointerMoved(pos));
                }
                events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                if !pressed {
                    events.push(egui::Event::PointerGone);
                }
                self.frame(events, input);
            }
            self.frames(3);
        }

        fn swipe(&mut self, bounds: Rect, down: bool) {
            let top = bounds.top() + 80.0;
            let bottom = bounds.bottom() - 64.0;
            assert!(bottom - top >= 48.0, "the scroll surface needs a usable finger gesture: {bounds:?}");
            // Short, deliberate swipes let each 48 pt row become visible between gestures;
            // a full-height fling can skip an entire section on the larger iPads.
            let distance = (bottom - top).min(180.0);
            let (start, end) = if down { (top, top + distance) } else { (bottom, bottom - distance) };
            for step in 0..=24 {
                let pos = egui::pos2(bounds.center().x, egui::lerp(start..=end, step as f32 / 24.0));
                let (phase, native_phase) = match step {
                    0 => (egui::TouchPhase::Start, Phase::Down),
                    24 => (egui::TouchPhase::End, Phase::Up),
                    _ => (egui::TouchPhase::Move, Phase::Move),
                };
                let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
                input.push(PointerEvent::new(Source::Touch, 2, native_phase, pos, 0.0));
                input.note_touch_source(egui::TouchId(2), Source::Touch);
                let mut events = vec![
                    egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(2), phase, pos, force: None },
                    egui::Event::PointerMoved(pos),
                ];
                if matches!(step, 0 | 24) {
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: step == 0,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                if step == 24 {
                    events.push(egui::Event::PointerGone);
                }
                self.frame(events, input);
            }
            self.frames(24);
        }

        fn scroll_surface(&self, sheet: bool) -> Rect {
            rect_of(if sheet { "tablet:sheet:scroll" } else { "tablet:tools:scroll" }).expect("the scroll surface is open")
        }

        fn reveal(&mut self, handle: &str, sheet: bool) -> Rect {
            if let Some(rect) = rect_of(handle) {
                return self.target_in(handle, rect, sheet);
            }
            // Walk down the actual list, then back up if a repeated workflow needs an earlier row.
            for down in [false, true] {
                for _ in 0..24 {
                    self.swipe(self.scroll_surface(sheet), down);
                    if let Some(rect) = rect_of(handle) {
                        return self.target_in(handle, rect, sheet);
                    }
                }
            }
            panic!("the real scroll surface never exposed {handle} at {:?}", self.size);
        }

        fn target_in(&self, handle: &str, rect: Rect, sheet: bool) -> Rect {
            let target = self.target(handle);
            assert_eq!(rect, target);
            assert!(self.scroll_surface(sheet).contains_rect(target), "{handle} escaped its scroll surface");
            target
        }

        fn open_tools(&mut self) {
            if rect_of("tablet:tools:hide").is_none() {
                self.tap("tablet:tools:tabs");
            }
            self.target("tablet:tools:hide");
        }

        fn section(&mut self, id: &str) {
            self.open_tools();
            let handle = format!("tablet:section:{id}");
            let rect = self.reveal(&handle, false);
            self.tap_at(rect.center());
        }

        fn tool(&mut self, id: &str) -> Rect {
            self.open_tools();
            self.reveal(&format!("toolbar:{id}"), false)
        }

        fn sheet_row(&mut self, id: &str) -> Rect {
            self.reveal(&format!("tablet:sheet:{id}"), true)
        }

        fn menu_pick(&mut self, id: &str) {
            self.tap("tablet:header:menu");
            let row = self.sheet_row(id);
            self.tap_at(row.center());
        }

        fn rectangle(&mut self) {
            self.h.app.run("sketch.create", json!({"plane":"XY", "name":"S"})).unwrap();
            self.h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[40,30]})).unwrap();
            self.frames(5);
        }
    }

    fn disjoint(rects: &[Rect]) {
        for (index, rect) in rects.iter().enumerate() {
            for other in &rects[..index] {
                assert!(!rect.intersects(*other), "touch targets overlap: {rect:?} and {other:?}");
            }
        }
    }

    #[test]
    fn german_chrome_keeps_touch_targets_separate_inside_each_device_safe_area() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.session.doc_mut().name = "Montagevorrichtung – verstellbare Anschlagplatte für Präzisionsbohrungen".into();
            ipad.frames(3);
            let header = rect_of("tablet:header").unwrap();
            let controls = ["tablet:header:home", "tablet:header:documents", "tablet:header:workspace", "tablet:header:search", "tablet:header:menu"]
                .map(|handle| ipad.target(handle));
            assert!(controls.iter().all(|rect| header.contains_rect(*rect)));
            disjoint(&controls);
            let history = [ipad.target("tablet:header:undo"), ipad.target("tablet:header:redo")];
            disjoint(&controls.into_iter().chain(history).collect::<Vec<_>>());
            let nav = ["fit", "home", "selection_mode", "visual_style", "display"].map(|id| ipad.target(&format!("nav:slot:{id}")));
            disjoint(&nav);
            assert!(header.top() >= 24.0);
            let tools = rect_of("tablet:tools").unwrap();
            assert!(ipad.h.ctx.content_rect().contains_rect(tools));
            assert!(!header.intersects(tools), "the vertical list leaves the app bar clear");
            disjoint(&[tools, ipad.target("tablet:view.browser"), ipad.target("tablet:view.timeline")]);
            let frame = ipad.h.app.universal_panel_frame().unwrap();
            let render = solidcraft_ui_egui::panel_runtime::egui_rect(frame.layout.render_domain);
            assert_eq!(render.top(), ipad.h.ctx.content_rect().top(), "the model reaches behind the floating header; no edge bar reserves a band");
            let history_card = rect_of("tablet:history").unwrap();
            assert!(history_card.left() > header.right());
            assert_eq!(history_card.top(), header.top());
            assert!(header.width() < render.width(), "only the floating card occupies the top edge");
            ipad.menu_pick("input_mode");
            assert!(!ipad.h.app.preferences.pencil_mode, "the German mode control in Menu accepts a finger tap");
        }
    }

    #[test]
    fn selection_dots_follow_engine_picks_in_the_rail_and_full_section() {
        use solidcraft_engine::Sel;
        for theme in ["light", "dark"] {
            let mut ipad = Ipad::new(1133.0, 744.0);
            ipad.h.app.preferences.theme = theme.into();
            ipad.h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
            ipad.h.app.session.selection.clear();
            ipad.frames(4);
            let dot = |ipad: &Ipad, rect: Rect| -> Option<Pos2> {
                let t = solidcraft_theme::Tokens::get();
                ipad.h.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Circle(circle) if circle.radius == t.space_3 && circle.fill == t.accent && rect.contains(circle.center) => {
                        Some(circle.center)
                    }
                    _ => None,
                })
            };
            ipad.tool("solid.fillet");
            ipad.frames(240); // Let the real reveal swipe settle before comparing selection layouts.
            let initial = ipad.tool("solid.fillet");
            assert!(dot(&ipad, initial).is_none());
            ipad.h.app.session.selection = vec![Sel::Edge { body: "Body1".into(), index: 0, point: Default::default() }];
            ipad.frames(3);
            let fillet = ipad.tool("solid.fillet");
            assert_eq!(fillet, initial, "selection does not move the tool");
            assert!(dot(&ipad, fillet).is_some());
            let chamfer = ipad.tool("solid.chamfer");
            assert!(dot(&ipad, chamfer).is_some());
            let shell = ipad.tool("solid.shell");
            assert!(dot(&ipad, shell).is_none());
            ipad.section("catalog/model/modify");
            let fillet = ipad.tool("solid.fillet");
            assert!(dot(&ipad, fillet).is_some(), "expanded sections use the same selection hint");
            ipad.h.app.session.selection = vec![Sel::Face { body: "Body1".into(), index: 0, point: Default::default() }];
            ipad.frames(3);
            let shell = ipad.tool("solid.shell");
            assert!(dot(&ipad, shell).is_some());
            ipad.h.app.session.selection.clear();
            ipad.frames(3);
            let shell = ipad.tool("solid.shell");
            assert!(dot(&ipad, shell).is_none());
            ipad.h.app.session.selection = vec![Sel::Edge { body: "Body1".into(), index: 0, point: Default::default() }];
            ipad.frames(3);
            let fillet = ipad.tool("solid.fillet");
            ipad.tap_at(dot(&ipad, fillet).unwrap());
            assert_eq!(
                ipad.h.call("ui.inspect", json!({}))["result"]["dialog"]["command"],
                "solid.fillet",
                "the indicator belongs to the full action target"
            );
        }
    }

    #[test]
    fn sketch_finish_and_cancel_remain_distinct_and_operable_in_both_orientations() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            ipad.rectangle();
            ipad.section("catalog/sketch/finish_sketch");
            ipad.tool("sketch.finish");
            let cancel = ipad.tool("sketch.cancel");
            // Re-read after scrolling so the tap never uses a stale row position.
            let finish = ipad.target("toolbar:sketch.finish");
            disjoint(&[finish, cancel]);
            ipad.tap_at(finish.center());
            assert!(ipad.h.app.session.active_sketch.is_none());
            let saved = ipad.h.app.session.doc.to_json();
            ipad.h.app.run("sketch.edit", json!({"sketch":"S"})).unwrap();
            ipad.h.app.run("sketch.line", json!({"points":[[0,50],[30,50]], "infer":false})).unwrap();
            ipad.resize(height, width);
            disjoint(&[ipad.target("view:confirm:ok"), ipad.target("view:confirm:cancel")]);
            ipad.section("catalog/sketch/finish_sketch");
            let cancel = ipad.tool("sketch.cancel");
            ipad.tap_at(cancel.center());
            assert!(ipad.h.app.session.active_sketch.is_none());
            assert_eq!(ipad.h.app.session.doc.to_json(), saved, "Cancel restores this sketch edit, at {width} x {height}");
        }
    }

    #[test]
    fn tapping_search_requests_the_keyboard_and_keeps_touch_results_above_it() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            ipad.tap("tablet:header:search");
            ipad.frames(12);
            assert!(ipad.h.app.ui.palette_open);
            assert!(
                ipad.h.output.ime.is_some(),
                "an explicit Search tap requests native text entry at {width} x {height}, focus={:?}",
                ipad.h.ctx.memory(|m| m.focused())
            );
            ipad.bottom = if width > height { 443.0 } else { 340.0 };
            ipad.frames(5);
            ipad.frame(vec![egui::Event::Text("extrude".into())], PointerFrame { native_touch_pointer: true, ..Default::default() });
            ipad.frames(5);
            assert_eq!(ipad.h.app.sbox.text, "extrude");
            ipad.target("palette:search");
            let results = solidcraft_ui_registry::handles("menu:");
            assert!(!results.is_empty(), "the live search has command results");
            let content = ipad.h.ctx.content_rect();
            assert!(results.iter().any(|(id, _)| rect_of(id).is_some_and(|rect| rect.height() >= 48.0 && content.contains_rect(rect))));
        }
    }

    #[test]
    fn document_menu_with_a_long_german_name_repositions_after_rotation() {
        for (width, height) in SIZES.into_iter().step_by(2) {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.session.doc_mut().name = "Schweißvorrichtung mit austauschbaren Positionieranschlägen und Sicherheitsabdeckung".into();
            ipad.frames(3);
            let before = ipad.h.app.ui.show_browser;
            ipad.tap("tablet:header:documents");
            let document = ipad.sheet_row("document:0");
            assert!(ipad.h.ctx.content_rect().contains_rect(document));
            ipad.resize(height, width);
            let document = ipad.sheet_row("document:0");
            ipad.tap_at(document.center());
            assert_eq!(ipad.h.app.docs.active, 0, "the rotated document row still selects its design");
            assert_eq!(ipad.h.app.ui.show_browser, before, "selecting a document must not toggle Browser");
            let browser = ipad.target("tablet:view.browser");
            let history = ipad.target("tablet:view.timeline");
            disjoint(&[browser, history]);
            ipad.tap_at(browser.center());
            assert_eq!(ipad.h.app.ui.show_browser, !before, "the corner action remains interactive after rotation");
            assert_eq!(ipad.h.app.docs.active, 0, "the Browser action does not change the document");
        }
    }

    #[test]
    fn active_dimension_toggles_identically_from_the_overview_and_full_section() {
        for (full_section, ends_tool) in [(false, true), (true, true), (false, false), (true, false)] {
            let mut ipad = if full_section { Ipad::new(1133.0, 744.0) } else { Ipad::new(1376.0, 1032.0) };
            ipad.h.app.preferences.language = "en".into();
            ipad.h.app.preferences.ribbon_click_ends_tool = ends_tool;
            ipad.h.app.preferences.ribbon_menus_skip_pinned = false;
            ipad.rectangle();
            let sketch = ipad.h.app.session.active_sketch;
            let before = ipad.h.app.session.doc.to_json();
            if full_section {
                ipad.section("catalog/sketch/constrain");
            }
            for activation in 0..2 {
                let command = ipad.tool("sketch.dimension");
                ipad.tap_at(command.center());
                let expected = if activation == 0 || !ends_tool { Some("sketch.dimension") } else { None };
                assert_eq!(
                    ipad.h.app.tool.as_ref().map(|tool| tool.cmd),
                    expected,
                    "full section {full_section}, preference {ends_tool}, activation {activation}"
                );
                assert_eq!(ipad.h.app.session.active_sketch, sketch, "ending the dimension tool keeps the sketch open");
                assert_eq!(ipad.h.app.session.doc.to_json(), before, "starting or ending a tool does not alter its geometry");
            }
        }
    }

    #[test]
    fn inline_dimension_and_its_answers_stay_reachable_when_the_keyboard_reduces_the_view() {
        for ((width, height), saved_folded) in SIZES.into_iter().flat_map(|size| [false, true].map(|folded| (size, folded))) {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.preferences.ribbon_tabs_only = saved_folded;
            ipad.h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            let line = ipad.h.app.run("sketch.line", json!({"points":[[0,0],[30,0]], "infer":false})).unwrap()["curves"][0].clone();
            ipad.h.app.run("sketch.dimension", json!({"entities":[line], "value":30})).unwrap();
            let sketch = ipad.h.app.session.active_sketch.unwrap();
            let param = ipad.h.app.session.doc.sketch(sketch).unwrap().constraints.iter().find_map(|constraint| constraint.param.clone()).unwrap();
            ipad.h.call("ui.view", json!({"view":"top"}));
            ipad.frames(40);
            // A real finger action makes the value editor use the same number pad as iPad.
            ipad.tap("nav:slot:fit");
            assert!(matches!(ipad.h.app.pointers.latest(), Some((Source::Touch, _))), "the native tap retains its touch source between frames");
            let header_height = rect_of("tablet:header").unwrap().height();
            let original = ipad.h.app.session.doc.param(&param).unwrap().expr.clone();
            for commit in [false, true] {
                solidcraft_ui_egui::dim_view::edit_param(&ipad.h.app, &param);
                ipad.frames(5);
                assert!(solidcraft_ui_egui::dim_view::editing());
                // Touch editing starts with SolidCraft's number pad. Only its Keyboard key
                // asks UIKit for the system keyboard whose insets are simulated below.
                // The app's language scope ends with the frame; resolve its saved language here.
                let locale = solidcraft_ui_text::Locale::for_language(&ipad.h.app.preferences.language);
                let keyboard_handle = format!("dialog:button::{}", locale.text("ui.number_pad_keyboard"));
                let keyboard = rect_of(&keyboard_handle).expect("the inline number pad offers the system keyboard");
                assert!(ipad.h.ctx.content_rect().contains_rect(keyboard), "the number pad's Keyboard key is reachable");
                assert!(keyboard.width() >= 44.0 && keyboard.height() >= 44.0, "the pad key is a native-size touch target: {keyboard:?}");
                assert!(ipad.h.output.ime.is_none(), "the number pad must not request the system keyboard");
                ipad.tap_at(keyboard.center());
                assert!(solidcraft_ui_egui::dim_view::editing(), "switching keyboards does not answer the value editor");
                assert!(rect_of(&keyboard_handle).is_none(), "the system keyboard replaces the number pad");
                assert!(ipad.h.output.ime.is_some(), "the explicit Keyboard tap requests native text input");
                // The mini landscape keyboard includes its 56 pt native Paste accessory.
                // It leaves only 301 pt above the keyboard, including the status/app bars.
                ipad.bottom = if width > height { 443.0 } else { 340.0 };
                ipad.frames(5);
                let editor = ipad.h.ctx.memory(|memory| memory.area_rect(egui::Id::unique("sc_dim_edit_area"))).unwrap();
                assert!(ipad.h.ctx.content_rect().contains_rect(editor), "the keyboard clips the value field: {width} x {height}, {editor:?}");
                disjoint(&[editor, ipad.target("view:confirm:ok"), ipad.target("view:confirm:cancel")]);
                assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded, "keyboard avoidance must not change the saved ribbon choice");
                let keyboard_bottom = ipad.bottom;
                ipad.bottom = 20.0;
                ipad.frames(5);
                assert!(solidcraft_ui_egui::dim_view::editing(), "hiding the keyboard does not answer the value editor");
                assert_eq!(rect_of("tablet:header").unwrap().height(), header_height, "the header restores even while its value editor stays open");
                ipad.bottom = keyboard_bottom;
                ipad.frames(5);
                ipad.frame(vec![egui::Event::Text("45".into())], PointerFrame { native_touch_pointer: true, ..Default::default() });
                ipad.tap(if commit { "view:confirm:ok" } else { "view:confirm:cancel" });
                assert_eq!(ipad.h.app.session.active_sketch, Some(sketch));
                assert_eq!(ipad.h.app.session.doc.param(&param).unwrap().expr, if commit { "45" } else { original.as_str() });
                assert!(!solidcraft_ui_egui::dim_view::editing());
                ipad.bottom = 20.0;
                ipad.frames(5);
                assert_eq!(ipad.h.ctx.content_rect().bottom(), height - 20.0, "keyboard dismissal restores the full safe area");
                assert_eq!(ipad.h.ctx.viewport_rect().size(), vec2(width, height), "the drawable surface was not resized");
                assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded);
                assert_eq!(rect_of("tablet:header").unwrap().height(), header_height, "keyboard dismissal restores the header layout");
            }
        }
    }

    #[test]
    fn an_open_feature_dialog_survives_rotation_and_has_a_reachable_touch_cancel() {
        for (width, height) in SIZES.into_iter().step_by(2) {
            let mut ipad = Ipad::new(width, height);
            ipad.rectangle();
            ipad.h.app.run("sketch.finish", json!({})).unwrap();
            let before = ipad.h.app.session.doc.to_json();
            ipad.h.app.start("solid.extrude");
            for (w, h) in [(width, height), (height, width), (width, height)] {
                ipad.resize(w, h);
                assert!(ipad.h.app.dialog.is_some());
                let dialog = rect_of("dialog:outer").unwrap();
                assert!(ipad.h.ctx.content_rect().contains_rect(dialog), "feature dialog is clipped after {w} x {h}: {dialog:?}");
                disjoint(&[dialog, ipad.target("view:confirm:ok"), ipad.target("view:confirm:cancel")]);
            }
            ipad.tap("view:confirm:cancel");
            assert!(ipad.h.app.dialog.is_none());
            assert_eq!(ipad.h.app.session.doc.to_json(), before, "rotation and cancellation do not apply the feature preview");
        }
    }

    #[test]
    fn mini_extrude_can_be_applied_or_cancelled_above_the_keyboard_and_paste_accessory() {
        for (saved_folded, commit) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut ipad = Ipad::new(1133.0, 744.0);
            ipad.h.app.preferences.ribbon_tabs_only = saved_folded;
            ipad.rectangle();
            ipad.h.app.run("sketch.finish", json!({})).unwrap();
            ipad.frames(5);
            let before = ipad.h.app.session.doc.to_json();
            let header_height = rect_of("tablet:header").unwrap().height();
            ipad.h.app.start("solid.extrude");
            ipad.h.settle();
            ipad.frames(5);
            assert!(ipad.h.app.dialog.is_some());
            ipad.bottom = 443.0;
            ipad.frames(5);
            let dialog = rect_of("dialog:outer").unwrap();
            let content = ipad.h.ctx.content_rect();
            let answers = ["ok", "cancel"].map(|action| {
                // Floating feature dialogs may cover the viewport pair. Their equivalent
                // pinned footer action must then remain visible above the keyboard.
                let corner = rect_of(&format!("view:confirm:{action}")).filter(|rect| content.contains_rect(*rect) && !dialog.intersects(*rect));
                if let Some(rect) = corner {
                    assert!(rect.width() >= 48.0 && rect.height() >= 48.0);
                    rect
                } else {
                    let footer = rect_of(&format!("dialog:{action}")).expect("the feature dialog has an answer");
                    assert!(
                        footer.is_positive() && content.contains_rect(footer) && dialog.contains(footer.center()),
                        "{action} is hidden: {footer:?}, dialog {dialog:?}, content {content:?}, saved folded {saved_folded}"
                    );
                    footer
                }
            });
            disjoint(&answers);
            assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded);
            ipad.tap_at(answers[usize::from(!commit)].center());
            ipad.h.settle();
            ipad.frames(5);
            assert!(ipad.h.app.dialog.is_none(), "the visible answer must complete the actual extrusion dialog");
            if commit {
                ipad.h.step(&json!({"expect":{"bodies":1}})).unwrap();
            } else {
                assert_eq!(ipad.h.app.session.doc.to_json(), before, "Cancel drops the extrusion preview");
            }
            ipad.bottom = 20.0;
            ipad.frames(5);
            assert_eq!(ipad.h.app.preferences.ribbon_tabs_only, saved_folded);
            assert_eq!(rect_of("tablet:header").unwrap().height(), header_height);
        }
    }

    #[test]
    fn open_panels_leave_the_tucked_tool_handle_and_floating_header_clear() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            for panel in ["browser", "timeline"] {
                ipad.tap(&format!("tablet:view.{panel}"));
                let bounds = rect_of(if panel == "browser" { "browser:card" } else { "history:card" }).unwrap();
                let tools = rect_of("tablet:tools").unwrap();
                assert!(!bounds.intersects(tools), "{panel} overlaps the tucked tool handle at {width} x {height}: {bounds:?} / {tools:?}");
                assert!(!bounds.intersects(rect_of("tablet:header").unwrap()));
                assert!(!bounds.intersects(rect_of("tablet:history").unwrap()));
                assert!(ipad.h.ctx.content_rect().contains_rect(bounds));
                ipad.tap("tablet:tools:tabs");
                assert!(rect_of("tablet:tools:hide").is_some(), "the handle restores the tools");
            }
        }
    }

    #[test]
    fn tucked_tool_list_keeps_its_commands_reachable_after_a_portrait_landscape_change() {
        for (width, height) in SIZES.into_iter().step_by(2) {
            let mut ipad = Ipad::new(width, height);
            ipad.h.app.preferences.ribbon_tabs_only = true;
            ipad.frames(5);
            ipad.tap("tablet:tools:hide");
            assert!(rect_of("tablet:tools:hide").is_none(), "the list tucks after a finger tap");
            ipad.tap("tablet:tools:tabs");
            assert!(rect_of("tablet:tools:hide").is_some());
            ipad.resize(height, width);
            assert!(rect_of("tablet:tools:hide").is_some(), "rotation does not tuck a list opened by touch");
            let create = ipad.tool("sketch.create");
            ipad.tap_at(create.center());
            assert!(ipad.h.app.dialog.is_some(), "the real Create Sketch dialog starts after rotation");
            assert!(rect_of("tablet:tools:hide").is_none(), "starting a command tucks the list");
            assert!(ipad.h.app.preferences.ribbon_tabs_only, "tablet placement preserves the desktop ribbon preference");
        }
    }

    #[test]
    fn settings_can_be_opened_from_the_workspace_and_home_with_german_labels() {
        for (width, height) in SIZES {
            let mut ipad = Ipad::new(width, height);
            for home in [false, true] {
                if home {
                    ipad.tap("tablet:header:home");
                    assert!(ipad.h.app.home.open);
                }
                ipad.menu_pick("preferences");
                assert!(ipad.h.app.prefs_window.shell.open);
                let preferences = ipad.h.ctx.memory(|memory| memory.area_rect(egui::Id::unique("sc_prefs"))).unwrap();
                assert!(ipad.h.ctx.content_rect().contains_rect(preferences), "German settings are clipped at {width} x {height}: {preferences:?}");
                ipad.h.app.prefs_window.shell.open = false;
                ipad.frames(4);
            }
        }
    }

    #[test]
    fn fit_navigation_remains_operable_after_repeated_safe_area_and_size_changes() {
        let mut ipad = Ipad::new(SIZES[0].0, SIZES[0].1);
        ipad.h.app.run("solid.box", json!({"length":40, "width":30, "height":20, "corner":[100,20,0]})).unwrap();
        let document = ipad.h.app.session.doc.to_json();
        for (index, (width, height)) in SIZES.into_iter().enumerate() {
            ipad.bottom = if index % 2 == 0 { 20.0 } else { 300.0 };
            ipad.resize(width, height);
            ipad.h.app.cam_anim = None;
            ipad.h.app.cam.distance = 10000.0;
            ipad.frames(3);
            ipad.tap("nav:slot:fit");
            ipad.frames(40);
            assert!(ipad.h.app.cam.distance < 1000.0, "Fit must still act on the model at {width} x {height}");
            assert_eq!(ipad.h.app.session.doc.to_json(), document, "navigation must not edit the document");
            let nav = ["fit", "home", "selection_mode", "visual_style", "display"].map(|id| ipad.target(&format!("nav:slot:{id}")));
            disjoint(&nav);
        }
    }
}
