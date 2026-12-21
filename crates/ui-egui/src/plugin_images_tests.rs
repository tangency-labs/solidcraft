//! Package images: which paths are read, the icon check they pass, and where they are drawn.
use super::*;
use serde_json::json;

/// An icon in the app's subset: a filled square in the active accent, outlined in ink.
const SEAT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><title>Seat</title><path d="M12 12L52 12L52 52L12 52Z" fill="#236ead" stroke="#34465b" stroke-width="3"/></svg>"##;

fn package(tag: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    solidcraft_look::install_tables();
    let dir = std::env::temp_dir().join(format!("solidcraft-plugin-images-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, text) in files {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn entry(schema: serde_json::Value) -> solidcraft_engine::plugin::Entry {
    serde_json::from_value(json!({"name":"seat","effect":"edit","input_schema":schema})).unwrap()
}

#[test]
fn only_plain_relative_svg_paths_inside_the_package_are_read() {
    for ok in ["seat.svg", "icons/seat.svg", "icons/m3_short-v2.svg"] {
        assert!(valid_path(ok), "{ok}");
    }
    for bad in [
        "",
        "seat.png",
        "seat.SVG",
        "/etc/seat.svg",
        "../seat.svg",
        "icons/../seat.svg",
        "./seat.svg",
        "icons//seat.svg",
        "C:\\seat.svg",
        "https://example.com/seat.svg",
        "icons\\seat.svg",
        "seat .svg",
        "%2e%2e/seat.svg",
    ] {
        assert!(!valid_path(bad), "{bad}");
    }
    assert!(!valid_path(&format!("{}.svg", "a".repeat(130))));
}

#[test]
fn package_images_pass_the_icon_check_or_are_left_out() {
    let red = SEAT.replace("#236ead", "#ff0000");
    let linked = SEAT.replace("<title>Seat</title>", "<image href='https://example.com/a.png'/>");
    let text = SEAT.replace("<title>Seat</title>", "<text>Hi</text>");
    let wrong_size = SEAT.replace(r#"viewBox="0 0 64 64""#, r#"viewBox="0 0 640 640""#);
    let big = SEAT.replace("<title>Seat</title>", &"<title>x</title>".repeat(5000));
    let dir = package(
        "check",
        &[
            ("icons/seat.svg", SEAT),
            ("icons/red.svg", &red),
            ("icons/linked.svg", &linked),
            ("icons/text.svg", &text),
            ("icons/wrong_size.svg", &wrong_size),
            ("icons/big.svg", &big),
        ],
    );
    let option = |path: &str| json!({"const": path, "x-solidcraft-icon": format!("icons/{path}.svg")});
    let schema = json!({"type":"object","x-solidcraft-icon":"icons/seat.svg","properties":{"series":{"type":"string","oneOf":[
        option("red"), option("linked"), option("text"), option("wrong_size"), option("big"), option("missing"),
        {"const":"outside","x-solidcraft-icon":"../outside.svg"}
    ]}}});
    let images = load(&dir, "inserts", &[entry(schema)]);
    assert_eq!(images.keys().collect::<Vec<_>>(), ["icons/seat.svg"], "only the image in the subset");
    let name = &images["icons/seat.svg"];
    assert!(name.starts_with("plugin:inserts:icons/seat.svg:"), "{name}");
    let resolved = solidcraft_ui_kit::icons::resolve(name);
    assert!(!resolved.placeholder, "drawn as its own artwork");
    // A changed file is another icon: the first one drawn never stands for it.
    std::fs::write(dir.join("icons/seat.svg"), SEAT.replace("M12 12", "M14 14")).unwrap();
    let again = load(&dir, "inserts", &[entry(json!({"type":"object","x-solidcraft-icon":"icons/seat.svg"}))]);
    assert_ne!(&again["icons/seat.svg"], name);
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_package_is_not_followed() {
    let outside = package("outside", &[("seat.svg", SEAT)]);
    let dir = package("links", &[]);
    std::os::unix::fs::symlink(outside.join("seat.svg"), dir.join("seat.svg")).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("icons")).unwrap();
    let schema = json!({"type":"object","x-solidcraft-icon":"seat.svg","properties":{"p":{"type":"string","oneOf":[
        {"const":"a","x-solidcraft-icon":"icons/seat.svg"}]}}});
    for kind in [solidcraft_engine::plugin::EntryKind::Command, solidcraft_engine::plugin::EntryKind::Importer] {
        let mut declared = entry(schema.clone());
        declared.kind = kind;
        assert!(load(&dir, "links", &[declared]).is_empty());
    }
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(outside);
}

#[test]
fn swatches_keep_pixels_and_cached_textures_until_the_package_is_reloaded() {
    let dir = package("swatch-cache", &[]);
    let schema = json!({"type":"object","properties":{"finish":{"type":"string","oneOf":[
        {"const":"oak","x-solidcraft-swatch":"oak.png"}
    ]}}});
    let entries = [entry(schema)];
    let save = |colour| image::RgbaImage::from_pixel(128, 64, image::Rgba(colour)).save(dir.join("oak.png")).unwrap();
    save([137, 61, 23, 128]);
    let images = read_swatches(&dir, &entries);
    let swatch = &images.swatches["oak.png"];
    assert_eq!(swatch.image.size, [128, 64]);
    assert_eq!(swatch.image.pixels[0], egui::Color32::from_rgba_unmultiplied(137, 61, 23, 128));
    let ctx = crate::fonts::test_context();
    let texture = swatch.texture(&ctx);
    assert_eq!(swatch.texture(&ctx).id, texture.id);
    std::fs::write(dir.join("oak.png"), b"corrupted after loading").unwrap();
    assert_eq!(swatch.texture(&ctx).id, texture.id, "frames use the cache without touching the file");
    assert!(read_swatches(&dir, &entries).swatches.is_empty(), "a bad reload omits the image");
    save([32, 64, 96, 255]);
    let changed = read_swatches(&dir, &entries);
    assert_ne!(changed.swatches["oak.png"].texture(&ctx).id, texture.id, "changed artwork gets a fresh texture");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_command_icon_and_option_pictures_are_drawn_where_the_command_is() {
    use crate::plugin_menu::{Input, command_icon, form, open_entry};
    let dir = package("drawn", &[("seat.svg", SEAT), ("std.svg", SEAT), ("short.svg", &SEAT.replace("M12 12", "M20 20"))]);
    let schema = json!({"type":"object","x-solidcraft-icon":"seat.svg","properties":{"series":{"type":"string","default":"standard","oneOf":[
        {"const":"standard","title":"Standard","x-solidcraft-icon":"std.svg"},
        {"const":"short","title":"Short","x-solidcraft-icon":"short.svg"}]}}});
    let seat = entry(schema.clone());
    let mut plugin = crate::plugin_menu::Listed {
        id: "inserts".into(),
        name: "Inserts".into(),
        version: "1.0.0".into(),
        description: String::new(),
        path: dir.to_string_lossy().into_owned(),
        approval: String::new(),
        disabled: false,
        groups: Default::default(),
        entries: vec![seat.clone()],
        ribbon_groups: Vec::new(),
        panel_entries: Default::default(),
        images: Default::default(),
        declarations: Default::default(),
        swatches: Default::default(),
        shaders: Vec::new(),
        tints: Vec::new(),
        panels: Vec::new(),
        shader_settings: Default::default(),
        pictures: Vec::new(),
        updates: None,
        themes: Vec::new(),
        screen: None,
        screen_shader: None,
        screen_frames: false,
    };
    assert_eq!(command_icon(&plugin, &seat), GENERIC, "no image read: the generic plugin icon");
    plugin.images = load(&dir, "inserts", &plugin.entries);
    let icon = command_icon(&plugin, &seat).to_owned();
    assert!(icon.starts_with("plugin:inserts:seat.svg:"), "{icon}");
    // The option pictures, in option order; a value is still what is sent.
    let fields = form(&schema).unwrap();
    assert_eq!(fields[0].0.images, ["std.svg", "short.svg"]);
    assert_eq!(fields[0].1, Input::Choice(Some(0)));
    let some = json!({"type":"string","oneOf":[{"const":"a","x-solidcraft-icon":"a.svg"},{"const":"b"}]});
    assert!(form(&json!({"type":"object","properties":{"p":some}})).unwrap()[0].0.images.is_empty(), "pictures only when every option has one");
    let wrong = json!({"type":"string","oneOf":[{"const":"a","x-solidcraft-icon":7}]});
    assert_eq!(form(&json!({"type":"object","properties":{"p":wrong}})), None);
    // The ribbon button and the dialog's header carry it.
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = vec![plugin];
    assert_eq!(crate::plugin_menu::ribbon_buttons(&h.app)[0].icon, icon);
    open_entry(&mut h.app, 0, 0);
    h.frames(2);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().icon, icon);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ribbon_group_icons_are_loaded_from_the_package_and_missing_or_invalid_images_fall_back() {
    let root = package("ribbon-groups", &[("gears/icons/gears.svg", SEAT), ("gears/icons/bad.svg", "<svg><text>bad</text></svg>")]);
    let dir = root.join("gears");
    let manifest = json!({
        "id":"gears", "name":"Gears", "version":"1", "capabilities":["commands@0.1"],
        "runtime":{"module":"plugin.wasm","commands":[],"entries":["spur","bevel","worm"],"ribbon_groups":[
            {"label":"Gears","icon":"icons/gears.svg","entries":["spur"]},
            {"label":"Missing","icon":"icons/missing.svg","entries":["bevel"]},
            {"label":"Invalid","icon":"icons/bad.svg","entries":["worm"]}
        ]}
    });
    // The package reader hashes but never executes the component when listing metadata.
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("plugin.wasm"), []).unwrap();
    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.session.plugin_state.packages.insert("gears".into(), dir.to_string_lossy().into_owned());
    app.plugin_menu.listed = crate::plugin_menu::list(&app, None);
    assert_eq!(app.plugin_menu.listed.len(), 1);
    assert_eq!(app.plugin_menu.listed[0].ribbon_groups.len(), 3, "discovery keeps the declaration");
    let buttons = crate::plugin_menu::ribbon_buttons(&app);
    assert_eq!(buttons.len(), 3);
    assert!(buttons[0].icon.starts_with("plugin:gears:icons/gears.svg:"));
    assert!(!solidcraft_ui_kit::icons::resolve(&buttons[0].icon).placeholder);
    assert_eq!(buttons[1].icon, GENERIC);
    assert_eq!(buttons[2].icon, GENERIC);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn importer_icons_reach_ribbon_buttons_menus_and_dialogs_with_the_command_fallback() {
    use crate::plugin_menu::{command_icon, open_entry, ribbon_buttons, rows};
    use crate::plugin_slots::{Slot, items};

    let red = SEAT.replace("#236ead", "#ff0000");
    let wrong_size = SEAT.replace(r#"viewBox="0 0 64 64""#, r#"viewBox="0 0 640 640""#);
    let big = SEAT.replace("<title>Seat</title>", &"<title>x</title>".repeat(5000));
    let root = package(
        "importer-drawn",
        &[("imports/seat.svg", SEAT), ("imports/red.svg", &red), ("imports/size.svg", &wrong_size), ("imports/big.svg", &big)],
    );
    let cases = [
        ("custom", Some(json!("seat.svg"))),
        ("missing", Some(json!("missing.svg"))),
        ("invalid", Some(json!("red.svg"))),
        ("size", Some(json!("size.svg"))),
        ("big", Some(json!("big.svg"))),
        ("outside", Some(json!("../seat.svg"))),
        ("wrong-type", Some(json!(7))),
        ("default", None),
    ];
    let entries: Vec<_> = cases
        .iter()
        .map(|(name, icon)| {
            let mut schema = json!({"type":"object"});
            if let Some(icon) = icon {
                schema[KEY] = icon.clone();
            }
            json!({"name":name,"kind":"importer","extensions":["sample"],"input_schema":schema,
                "slots":[{"kind":"menu","name":"File"},{"kind":"menu","name":"Help"},{"kind":"ribbon","name":"Inspect"}]})
        })
        .collect();
    std::fs::write(root.join("imports/entry.wasm"), []).unwrap();
    std::fs::write(
        root.join("imports/plugin.json"),
        json!({"id":"imports","name":"Imports","version":"1","capabilities":["formats@0.1"],
            "runtime":{"module":"entry.wasm","commands":[],"entries":entries}})
        .to_string(),
    )
    .unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.session.plugin_state.plugins_dir = Some(root.clone());
    h.app.plugin_menu.listed = crate::plugin_menu::list(&h.app, Some(&root));
    h.app.plugin_menu.loaded = true;
    assert_eq!(h.app.plugin_menu.listed.len(), 1);
    let plugin = &h.app.plugin_menu.listed[0];
    assert_eq!(plugin.images.len(), 1, "only the valid image is loaded");
    let custom = plugin.images["seat.svg"].clone();
    assert!(!solidcraft_ui_kit::icons::resolve(&custom).placeholder);
    let expected: Vec<_> = (0..cases.len()).map(|i| if i == 0 { custom.as_str() } else { GENERIC }).collect();
    for (entry, icon) in plugin.entries.iter().zip(&expected) {
        assert_eq!(command_icon(plugin, entry), *icon);
        let mut command = entry.clone();
        command.kind = solidcraft_engine::plugin::EntryKind::Command;
        assert_eq!(command_icon(plugin, &command), *icon, "the same resolver handles both entry kinds");
    }
    assert_eq!(ribbon_buttons(&h.app).iter().map(|b| b.icon.as_str()).collect::<Vec<_>>(), expected);
    let plugin_rows = rows(&h.app);
    let menu_node = &plugin_rows[3];
    assert!(!menu_node.children.is_empty(), "one submenu for these importer entries");
    let sub = &menu_node.children;
    let menu_icons: Vec<_> = sub.iter().map(|item| &*item.icon).collect();
    let mut expected_menu = expected.clone();
    *expected_menu.last_mut().unwrap() = "";
    assert_eq!(menu_icons, expected_menu, "an unannotated Plugins menu row keeps its previous appearance");

    // Harness startup already started discovery for its original plugins folder. Replacing
    // that folder invalidates the old snapshot, including an in-flight empty discovery.
    crate::plugin_slots::invalidate(&mut h.app);
    crate::plugin_slots::refresh(&mut h.app);
    crate::plugin_slots::wait_for_discovery(&mut h.app);
    for name in ["File", "Help"] {
        let entries = items(&h.app, Slot::Menu(name));
        assert_eq!(entries.iter().map(|item| item.icon.as_str()).collect::<Vec<_>>(), expected);
    }
    let file = crate::toolbar::file_rows(&h.app);
    let file_icons: Vec<_> = file
        .iter()
        .filter_map(|row| match row {
            item if item.id.starts_with("imports.") => Some(&*item.icon),
            _ => None,
        })
        .collect();
    assert_eq!(file_icons, expected, "File menu rows use the same checked icons");
    crate::test_support::frame(&h.ctx, egui::RawInput::default(), |ui| {
        let groups = crate::plugin_slots::ribbon_groups(&h.app, ui, "INSPECT");
        let group = groups[0].group(ui);
        assert_eq!(group.buttons.iter().map(|button| button.icon).collect::<Vec<_>>(), expected);
        assert_eq!(group.more.iter().map(|row| row.icon.clone()).collect::<Vec<_>>(), expected);
    });
    for (i, icon) in expected.iter().enumerate() {
        open_entry(&mut h.app, 0, i);
        assert_eq!(h.app.plugin_menu.dialogs.pop().unwrap().icon, *icon);
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn panel_button_package_icons_load_and_missing_or_refused_images_show_label_alone() {
    use solidcraft_engine::plugin::{PanelSnapshot, ui as model};

    let root = package("panel-icons", &[("cam/icons/up.svg", SEAT), ("cam/icons/bad.svg", "<svg><text>bad</text></svg>")]);
    let dir = root.join("cam");
    let manifest = json!({
        "id": "cam", "name": "CAM", "version": "1", "capabilities": ["commands@0.2", "ui@0.1"],
        "runtime": {
            "module": "plugin.wasm",
            "commands": [],
            "entries": ["move-up", "move-down", "bad-icon", "outside-icon", "stock", "plain", "run"],
            "ui": {
                "ui_version": 1,
                "panels": [{
                    "id": "ops",
                    "title": "Operations",
                    "zones": ["right"],
                    "layout": {
                        "root": 0,
                        "nodes": [
                            {"widget": {"group": [1, 2]}},
                            {"widget": {"toolbar": [
                                {"label": "Same", "icon": "icons/up.svg", "entry": "move-up"},
                                {"label": "Same", "icon": "icons/missing.svg", "entry": "move-down"},
                                {"label": "Same", "icon": "icons/bad.svg", "entry": "bad-icon"},
                                {"label": "Same", "icon": "../up.svg", "entry": "outside-icon"},
                                {"label": "Same", "icon": "box", "entry": "stock"},
                                {"label": "Same", "icon": null, "entry": "plain"}
                            ]}},
                            {"widget": {"button": {"label": "Same", "icon": "icons/up.svg", "entry": "run"}}}
                        ]
                    }
                }]
            }
        }
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("plugin.wasm"), []).unwrap();

    let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.session.plugin_state.packages.insert("cam".into(), dir.to_string_lossy().into_owned());
    app.plugin_menu.listed = crate::plugin_menu::list(&app, None);
    assert_eq!(app.plugin_menu.listed.len(), 1);
    let listed = &app.plugin_menu.listed[0];
    assert_eq!(listed.images.keys().collect::<Vec<_>>(), ["icons/up.svg"], "only valid package SVGs are loaded");
    let registered = listed.images["icons/up.svg"].as_str();
    assert!(registered.starts_with("plugin:cam:icons/up.svg:"), "{registered}");
    assert!(!solidcraft_ui_kit::icons::resolve(registered).placeholder);

    assert_eq!(crate::panel_runtime::resolve_plugin_panel_icon(Some("icons/up.svg"), Some(&listed.images)), Some(registered));
    assert_eq!(crate::panel_runtime::resolve_plugin_panel_icon(Some("icons/missing.svg"), Some(&listed.images)), None);
    assert_eq!(crate::panel_runtime::resolve_plugin_panel_icon(Some("icons/bad.svg"), Some(&listed.images)), None);
    assert_eq!(crate::panel_runtime::resolve_plugin_panel_icon(Some("../up.svg"), Some(&listed.images)), None);
    assert_eq!(crate::panel_runtime::resolve_plugin_panel_icon(Some("box"), Some(&listed.images)), Some("box"));
    assert_eq!(crate::panel_runtime::resolve_plugin_panel_icon(None, Some(&listed.images)), None);

    let panel = PanelSnapshot {
        plugin: "cam".into(),
        units: "mm".into(),
        plugin_name: "CAM".into(),
        approval: listed.approval.clone(),
        ui_version: listed.declarations.ui_version,
        panel: listed.declarations.panels[0].clone(),
        data: model::PanelData::default(),
        visible: true,
        visibility_revision: 0,
    };
    let ctx = crate::fonts::test_context();
    let mut actions = Vec::new();
    crate::test_support::frame(
        &ctx,
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 300.0))), ..Default::default() },
        |ui| {
            crate::panel_runtime::draw_plugin_panel_with_images(ui, &panel, Some(&listed.images), 0, &mut actions, "mm", 0);
        },
    );
    let width = |entry: &str| crate::scenario::rect_of(&format!("plugin-panel:cam:ops:button:{entry}")).unwrap().width();
    let plain_w = width("plain");
    assert!(width("move-up") > plain_w, "valid package SVG icon is drawn next to the toolbar button label");
    assert!(width("run") > plain_w, "valid package SVG icon is drawn next to the standalone button label");
    assert!(width("stock") > plain_w, "host registry icon keeps drawing next to the label");
    assert_eq!(width("move-down"), plain_w, "missing package SVG falls back to label alone");
    assert_eq!(width("bad-icon"), plain_w, "refused package SVG falls back to label alone");
    assert_eq!(width("outside-icon"), plain_w, "outside package SVG falls back to label alone");

    // Panel icons share the 64-image cap with entry icons.
    let cap_dir = package("panel-cap", &[("z-panel.svg", SEAT)]);
    let mut options = Vec::new();
    for index in 0..MAX_IMAGES {
        let name = format!("a-{index:02}.svg");
        std::fs::write(cap_dir.join(&name), SEAT).unwrap();
        options.push(json!({"const": index.to_string(), "x-solidcraft-icon": name}));
    }
    let cap_entry = entry(json!({"type":"object","properties":{"choice":{"type":"string","oneOf":options}}}));
    let over_button = model::ButtonSpec { label: "Over".into(), icon: Some("z-panel.svg".into()), entry: "seat".into(), enabled: None };
    let cap_ui = model::Declarations {
        ui_version: 1,
        panels: vec![model::PanelSpec {
            id: "ops".into(),
            title: "Operations".into(),
            zones: vec![model::DockZone::Right],
            initially_visible: true,
            default_height: None,
            layout: model::Layout { root: 0, nodes: vec![model::Node { widget: model::Widget::Button(over_button) }] },
        }],
        workspaces: Vec::new(),
    };
    let capped = load_all(&cap_dir, "cap", &[cap_entry], &[], Some(&cap_ui));
    assert_eq!(capped.len(), MAX_IMAGES);
    assert!(!capped.contains_key("z-panel.svg"), "65th image across entries and panel buttons is omitted");

    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(cap_dir);
}

#[test]
fn panel_artwork_reloads_clear_stale_images_and_readiness_repaints() {
    let ctx = crate::fonts::test_context();
    let prefix = "plugin-panel:review:main";
    let old = Swatches::default();
    let report = solidcraft_engine::plugin::swatches::Report {
        pictures: [("step.png".into(), solidcraft_engine::plugin::swatches::Swatch { size: [1, 1], rgba: vec![255; 4] })].into(),
        ..Default::default()
    };
    old.set(artwork(report)).unwrap();
    register_panel(&ctx, prefix, Some(&old));
    let key = egui::Id::unique(("plugin-ui-image", prefix, "step.png"));
    assert!(ctx.data_mut(|data| data.get_temp::<egui::load::SizedTexture>(key)).is_some());
    let pending = Swatches::default();
    register_panel(&ctx, prefix, Some(&pending));
    assert!(ctx.data_mut(|data| data.get_temp::<egui::load::SizedTexture>(key)).is_none());
    let repaints = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = repaints.clone();
    ctx.set_request_repaint_callback(move |_| {
        observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    // Consume startup repaint requests before completing the worker.
    for _ in 0..3 {
        crate::test_support::frame(&ctx, egui::RawInput::default(), |_| {});
    }
    let before = repaints.load(std::sync::atomic::Ordering::SeqCst);
    std::thread::spawn(move || pending.set(Artwork::default()).unwrap()).join().unwrap();
    assert!(repaints.load(std::sync::atomic::Ordering::SeqCst) > before);
    register_panel(&ctx, prefix, Some(&old));
    let removed = Swatches::default();
    removed.set(Artwork::default()).unwrap();
    register_panel(&ctx, prefix, Some(&removed));
    assert!(ctx.data_mut(|data| data.get_temp::<egui::load::SizedTexture>(key)).is_none());
}

#[test]
fn package_panel_picture_above_layout_limit_loads_and_missing_picture_shows_alt() {
    let dir = std::env::temp_dir().join(format!("solidcraft-panel-picture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({"id":"sample", "name":"Sample", "version":"1", "capabilities":["commands@0.2","ui@0.4"],
        "runtime":{"module":"plugin.wasm", "entries":["make"], "commands":["inspect.measure"], "ui":{
            "ui_version":4, "panels":[{"id":"main", "title":"Guide", "zones":["right"], "layout":{"root":0,"nodes":[
                {"widget":{"controls":{"root":{"control":"image","id":"picture","file":"step.png","alt":"The next step"}}}}
            ]}}], "workspaces":[]}}});
    let mut seed = 123456789u32;
    let pixels = image::RgbImage::from_fn(320, 320, |_, _| {
        let mut rgb = [0; 3];
        for byte in &mut rgb {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *byte = seed as u8;
        }
        image::Rgb(rgb)
    });
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    assert!((290 * 1024..330 * 1024).contains(&png.len()));
    std::fs::write(dir.join("step.png"), &png).unwrap();
    let parsed = solidcraft_engine::plugin::parse_package_manifest(&serde_json::to_vec(&manifest).unwrap(), "sample", &dir).unwrap();
    let declarations = parsed.runtime.unwrap().ui.unwrap();
    let report =
        solidcraft_engine::plugin::swatches::load_panel_images(&declarations, |path| solidcraft_engine::plugin::swatches::read_artwork(&dir, path));
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.pictures["step.png"].size, [320, 320]);
    let missing = solidcraft_engine::plugin::swatches::load_panel_images(&declarations, |_| Err("not found".into()));
    assert!(missing.pictures.is_empty());
    assert!(missing.warnings[0].contains("not found"));
    let ctx = crate::fonts::test_context();
    let root = &manifest["runtime"]["ui"]["panels"][0]["layout"]["nodes"][0]["widget"]["controls"]["root"];
    let output = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
        let host = crate::ui_kit::plugin_ui::Host { prefix: "plugin-panel:sample:main", data: &|_| None, browse: None, read_once: "Read once" };
        crate::ui_kit::plugin_ui::draw(ui, root, &host, &|_| false).unwrap();
    });
    fn has_alt(shape: &egui::epaint::Shape) -> bool {
        match shape {
            egui::epaint::Shape::Text(text) => text.galley.text() == "The next step",
            egui::epaint::Shape::Vec(shapes) => shapes.iter().any(has_alt),
            _ => false,
        }
    }
    assert!(output.shapes.iter().any(|shape| has_alt(&shape.shape)));
    let _ = std::fs::remove_dir_all(dir);
}
