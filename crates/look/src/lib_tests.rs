//! What installing SolidCraft's look gives the kit.
use super::*;
use solidcraft_theme::{AccentRamp, TabStyle, TabTable};
use solidcraft_ui_kit::{icons as kit_icons, theme_files, type_face};

/// The host's tab table, which is not the look's: it has none of the tabs the built-in themes
/// key per-tab surfaces by (Onyx's `tabs`), and every built-in loads under it.
const TABS: TabTable = TabTable::new(&[
    TabStyle { name: "DRAW", ramp: AccentRamp::Main, icon_accent: None },
    TabStyle { name: "SHAPE", ramp: AccentRamp::Surface, icon_accent: Some("surface") },
    TabStyle { name: "PAINT", ramp: AccentRamp::Render, icon_accent: None },
]);

#[test]
fn install_gives_the_kit_solidcrafts_icons_glyphs_fonts_and_themes() {
    solidcraft_theme::install_tabs(TABS);
    let ctx = egui::Context::default();
    install(&ctx);
    install(&ctx);
    // The icon set is SolidCraft's, the same static set, and draws its artwork.
    assert!(std::ptr::eq(kit_icons::installed(), &icons::SET));
    assert!(!kit_icons::resolve("extrude").placeholder);
    assert_eq!(kit_icons::installed().master_ids(), icons::SET.master_ids());
    // The glyphs are SolidCraft's: the compass ends have its pointer target.
    assert_eq!(kit_icons::glyphs::axis_radius(), compass::AXIS_RADIUS);
    // The built-in themes are every shipped file, each read.
    assert!(!themes::BUILTIN.is_empty());
    assert_eq!(theme_files::builtin().len(), themes::BUILTIN.len());
    // The fonts: Plex leads every weight family and the monospace one once a frame has begun.
    ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    let installed = ctx.fonts(|f| f.definitions().clone());
    let bundled = fonts::definitions();
    for family in type_face::sans_families().into_iter().chain([egui::FontFamily::Monospace]) {
        assert_eq!(installed.families.get(&family), bundled.families.get(&family), "{family:?}");
    }
    assert_eq!(installed.font_data["plex-sans"].bytes(), fonts::PLEX_SANS);
    assert_eq!(installed.font_data["plex-mono"].bytes(), fonts::PLEX_MONO);
    assert!(ctx.fonts_mut(|f| f.has_glyphs(&type_face::semibold(14.0), "Extrude")));
    let heading = ctx.global_style().text_styles[&egui::TextStyle::Heading].family.clone();
    assert_eq!(heading, type_face::semibold(1.0).family);
}

#[test]
fn highlighting_a_menu_command_keeps_its_artwork_and_readable_text() {
    let ctx = egui::Context::default();
    install(&ctx);
    let builtins = theme_files::read_builtin(themes::BUILTIN).unwrap();
    let defaults = [solidcraft_theme::Tokens::dark(), solidcraft_theme::Tokens::light()];
    for t in defaults.into_iter().chain(builtins.iter().map(theme_files::resolve)) {
        let _theme = solidcraft_theme::scoped_tokens(t);
        let [normal, highlighted] = [false, true].map(|highlighted| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut row = solidcraft_ui_kit::MenuItem::new("solid.extrude", "Extrude", "extrude");
                row.shortcut = "E";
                row.highlighted = highlighted;
                row.show(ui);
            });
            output.textures_delta.clear();
            let mut icon = None;
            let mut text = Vec::new();
            for clipped in &output.shapes {
                match &clipped.shape {
                    egui::Shape::Mesh(mesh) => icon = Some(mesh.texture_id),
                    egui::Shape::Text(label) => text.push(label.galley.job.sections[0].format.color),
                    _ => {}
                }
            }
            if highlighted {
                let fill = solidcraft_theme::composite(t.accent_soft, t.dialog_body);
                assert_eq!(text.len(), 2, "label and shortcut");
                assert!(text.iter().all(|ink| solidcraft_theme::contrast_ratio(*ink, fill) >= 4.5));
            }
            icon.expect("command icon")
        });
        assert_eq!(normal, highlighted, "the highlight must keep the original icon texture");
    }
}

/// Under a host whose tab table has none of SolidCraft's tabs, every built-in theme loads, Onyx
/// without the per-tab surfaces it keys by SolidCraft's tab names.
#[test]
fn every_builtin_theme_loads_under_a_host_with_other_tabs() {
    solidcraft_theme::install_tabs(TABS);
    // The look's icon set, which the built-ins' icon palettes are read against.
    install_tables();
    let read = theme_files::read_builtin(themes::BUILTIN).unwrap_or_else(|e| panic!("the built-in themes read: {e}"));
    assert_eq!(read.len(), themes::BUILTIN.len());
    let onyx = read.iter().find(|theme| theme.id == "onyx").expect("Onyx is built in");
    assert!(onyx.tabs.is_empty(), "{:?}", onyx.tabs.keys());
}

/// Text and icons read on the surfaces the UI paints them on, in Dark, Light and every built-in
/// theme (#9468): 4.5:1 for body text, 3:1 for dim labels, icons, bold labels and marks. Inks the
/// kit chooses for a fill go through `ink_on`; the rest are the theme's own pairs.
#[test]
fn every_builtin_theme_keeps_text_and_icons_readable_on_their_surfaces() {
    install_tables();
    let read = theme_files::read_builtin(themes::BUILTIN).unwrap_or_else(|e| panic!("the built-in themes read: {e}"));
    let mut themes = vec![("dark".to_string(), solidcraft_theme::Tokens::dark()), ("light".to_string(), solidcraft_theme::Tokens::light())];
    themes.extend(read.iter().map(|t| (t.id.clone(), theme_files::resolve(t))));
    let c = solidcraft_theme::contrast_ratio;
    let over = solidcraft_theme::composite;
    let ink_on = solidcraft_ui_kit::ink_on;
    let mut failures = Vec::new();
    for (id, t) in &themes {
        let selected = over(t.selected_bg, t.dialog_body);
        let pairs = [
            ("text on panel", t.text, t.panel, 4.5),
            ("form_ink on dialog_body", t.form_ink, t.dialog_body, 4.5),
            ("text_dim on panel", t.text_dim, t.panel, 3.0),
            ("text_dim on toolbar", t.text_dim, t.toolbar, 3.0),
            ("text_dim on hover", t.text_dim, over(t.hover, t.panel), 3.0),
            ("form_dim on hover", t.form_dim, over(t.hover, t.dialog_body), 3.0),
            ("form_success on dialog_body", t.form_success, t.dialog_body, 3.0),
            ("selected_ink on selected_bg", t.selected_ink, selected, 4.5),
            ("navigation menu: selected row", ink_on(t, selected, t.form_primary, 3.0), selected, 3.0),
            ("navigation menu: selected row's detail", ink_on(t, selected, t.form_dim, 3.0), selected, 3.0),
            ("suggestions: picked row", ink_on(t, selected, t.form_primary, 4.5), selected, 4.5),
            ("footer toggle that is on", ink_on(t, selected, t.form_ink, 4.5), selected, 4.5),
        ];
        for (what, ink, fill, floor) in pairs {
            let ratio = c(ink, fill);
            if ratio < floor {
                failures.push(format!("{id}: {what} {ratio:.2}:1 (floor {floor})"));
            }
        }
    }
    assert!(failures.is_empty(), "below the floor:\n{}", failures.join("\n"));
}

#[test]
fn cadmium_status_marks_are_readable_on_their_fills() {
    install_tables();
    let themes = theme_files::read_builtin(themes::BUILTIN).unwrap_or_else(|e| panic!("the built-in themes read: {e}"));
    for id in ["cadmium-dark", "cadmium-light"] {
        let theme = themes.iter().find(|theme| theme.id == id).unwrap_or_else(|| panic!("missing {id}"));
        let t = theme_files::resolve(theme);
        for (mark, ink, fill) in [("error", t.form_error, t.form_error_fill), ("success", t.form_success, t.form_success_fill)] {
            let ratio = solidcraft_theme::contrast_ratio(ink, fill);
            assert!(ratio >= 3.0, "{id} {mark} on its fill: {ratio:.2}:1");
        }
    }
}

/// The app bar's edit palette keeps its three levels apart and its hovered text readable on Onyx,
/// which sets the app bar's own colours over Dark. The kit checks its Dark and Light the same way
/// (`app_bar_edit_palette_has_three_distinct_levels_and_readable_foreground`), and the theme files
/// are the look's, so this half of the check lives here.
#[test]
fn app_bar_edit_palette_reads_on_onyx() {
    install_tables();
    let read = theme_files::read_builtin(themes::BUILTIN).unwrap_or_else(|e| panic!("the built-in themes read: {e}"));
    let onyx_file = read.iter().find(|theme| theme.id == "onyx").expect("Onyx is built in");
    let color = |name: &str| {
        onyx_file.colors.get(name).and_then(|v| v.as_str()).and_then(theme_files::parse_color).unwrap_or_else(|| panic!("Onyx's {name}"))
    };
    let t = solidcraft_theme::Tokens { app_bar: color("app_bar"), app_bar_text: color("app_bar_text"), ..solidcraft_theme::Tokens::dark() };
    let c = solidcraft_theme::contrast_ratio;
    let p = solidcraft_ui_kit::app_bar::edit_palette(t);
    let (a, b, foreground) = (c(p.card, p.item), c(p.item, p.hover), c(t.app_bar_text, p.hover));
    assert!(a >= 1.25 && b >= 1.25, "Onyx: separate levels {a}/{b}");
    assert!(foreground >= 4.5, "Onyx: hovered text remains legible {foreground}");
}

/// The themes in which a line is below 3:1 against what it is drawn on, by line (#39159). This list
/// only gets shorter: a colour that is raised leaves it, and a new theme or colour isn't added. Cadmium
/// Dark and Light are on it because they came before this check did.
const FAINT_LINES: &[(&str, &[&str])] = &[
    (
        "control_border on dialog_body",
        &[
            "akari",
            "amber-phosphor",
            "blueprint",
            "cadmium-dark",
            "cadmium-light",
            "catppuccin-mocha",
            "clay",
            "clay-dark",
            "cupertino",
            "dark",
            "graphite",
            "green-phosphor",
            "gruvbox-light",
            "light",
            "nord",
            "nosferatu",
            "okibi",
            "one-dark",
            "onyx",
            "solarized-dark",
            "solarized-light",
            "solidcraft-95",
            "tokyo-night",
        ],
    ),
    ("sketch_projected on the view", &["cadmium-light", "dark", "solidcraft-95"]),
    ("sketch_lost on the view", &["cadmium-dark", "cadmium-light", "dark", "solidcraft-95"]),
    ("sketch_construction on the view", &["cadmium-light", "cupertino", "light", "platinum-9", "solarized-light", "solidcraft-95"]),
    ("construction_geom on the view", &["cadmium-light", "dark", "solidcraft-95"]),
    ("axis_x on the view", &["cadmium-dark", "cadmium-light", "cupertino", "dark", "light", "solidcraft-95"]),
    ("axis_y on the view", &["cadmium-light", "cupertino", "gruvbox-light", "light", "platinum-9", "solarized-light"]),
    ("axis_z on the view", &["cadmium-light", "cupertino", "dark", "solarized-dark", "solidcraft-95"]),
];

/// Outlines of fields and the thin colours on the 3D view reach the 3:1 that WCAG 2.2 asks of what
/// is needed to recognise a control or a graphic, in Dark, Light and every built-in theme, except
/// where [`FAINT_LINES`] says so (#39159). On the view the weaker end of its gradient counts.
#[test]
fn outlines_and_view_lines_reach_three_to_one_except_the_known_faint_ones() {
    install_tables();
    let read = theme_files::read_builtin(themes::BUILTIN).unwrap_or_else(|e| panic!("the built-in themes read: {e}"));
    let mut themes = vec![("dark".to_string(), solidcraft_theme::Tokens::dark()), ("light".to_string(), solidcraft_theme::Tokens::light())];
    themes.extend(read.iter().map(|t| (t.id.clone(), theme_files::resolve(t))));
    // Translucent colours count as they show over the ground.
    let ratio = |ink, ground| solidcraft_theme::contrast_ratio(solidcraft_theme::composite(ink, ground), ground);
    let mut faint = std::collections::BTreeMap::new();
    for (id, t) in &themes {
        let on_view = |ink| ratio(ink, t.viewport_top).min(ratio(ink, t.viewport_bottom));
        for (line, contrast) in [
            ("control_border on dialog_body", ratio(t.control_border, t.dialog_body)),
            ("sketch_projected on the view", on_view(t.sketch_projected)),
            ("sketch_lost on the view", on_view(t.sketch_lost)),
            ("sketch_construction on the view", on_view(t.sketch_construction)),
            ("construction_geom on the view", on_view(t.construction_geom)),
            ("axis_x on the view", on_view(t.axis_x)),
            ("axis_y on the view", on_view(t.axis_y)),
            ("axis_z on the view", on_view(t.axis_z)),
        ] {
            if contrast < 3.0 {
                faint.insert((line, id.as_str()), contrast);
            }
        }
    }
    let known: std::collections::BTreeSet<_> = FAINT_LINES.iter().flat_map(|(line, ids)| ids.iter().map(move |id| (*line, *id))).collect();
    let new: Vec<String> =
        faint.iter().filter(|(at, _)| !known.contains(*at)).map(|((line, id), ratio)| format!("{id}: {line} {ratio:.2}:1")).collect();
    assert!(new.is_empty(), "below 3:1:\n{}", new.join("\n"));
    let passing: Vec<_> = known.iter().filter(|at| !faint.contains_key(*at)).collect();
    assert!(passing.is_empty(), "these reach 3:1 now, or are gone: take them off FAINT_LINES: {passing:?}");
}
