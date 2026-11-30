//! The Appearance page with a host that is no app: the settings' stored keys and defaults, the
//! helpers a host applies them with, and the page's controls, hooks and write-back.
use crate::prefs_appearance::*;
use crate::prefs_appearance_page::*;
use crate::prefs_window::{Host, HostPage, Labels, Options, Page, State, show};
use crate::test_support::pointer;
use crate::{Icon, settings_search};
use solidcraft_theme::ColorVision;
use solidcraft_ui_registry as registry;

/// A host with no SolidCraft code: it keeps the settings and the window's state, counts its hooks,
/// and can change its theme from its own theme rows, as a host's theme browser does.
#[derive(Default)]
struct NoAppHost {
    appearance: AppearanceSettings,
    window: State<AppearanceSettings>,
    /// The keys the host does not offer.
    missing: Vec<&'static str>,
    locked: Vec<&'static str>,
    /// What the theme rows set the theme to, on the frames they are drawn.
    picks: Option<&'static str>,
    hooks: Vec<&'static str>,
    sets: usize,
}

impl Host for NoAppHost {
    type Snapshot = AppearanceSettings;
    fn window(&mut self) -> &mut State<AppearanceSettings> {
        &mut self.window
    }
    fn window_ref(&self) -> &State<AppearanceSettings> {
        &self.window
    }
    fn take_snapshot(&self) -> AppearanceSettings {
        self.appearance.clone()
    }
    fn matches(&self, snapshot: &AppearanceSettings) -> bool {
        *snapshot == self.appearance
    }
    fn restore(&mut self, snapshot: &AppearanceSettings) -> Result<(), String> {
        self.appearance = snapshot.clone();
        Ok(())
    }
}

impl AppearanceHost for NoAppHost {
    fn appearance(&self) -> AppearanceSettings {
        self.appearance.clone()
    }
    fn set_appearance(&mut self, settings: AppearanceSettings) {
        self.appearance = settings;
        self.sets += 1;
    }
    fn offers(&self, key: &str) -> bool {
        !self.missing.contains(&key)
    }
    fn locked(&self, key: &str) -> bool {
        self.locked.contains(&key)
    }
    fn theme_count(&self) -> Option<usize> {
        Some(2)
    }
    fn theme_picker(&mut self, _ui: &mut egui::Ui) {
        self.hooks.push("theme_picker");
    }
    fn theme_rows(&mut self, _ui: &mut egui::Ui) {
        self.hooks.push("theme_rows");
        if let Some(theme) = self.picks {
            self.appearance.theme = theme.into();
        }
    }
    fn view_rows(&mut self, _ui: &mut egui::Ui) {
        self.hooks.push("view_rows");
    }
    fn theme_file_rows(&mut self, _ui: &mut egui::Ui) {
        self.hooks.push("theme_file_rows");
    }
    fn scale_preview(&mut self, _ui: &mut egui::Ui, _scale: f32) {
        self.hooks.push("scale_preview");
    }
    fn font_family_row(&mut self, _ui: &mut egui::Ui) {
        self.hooks.push("font_family_row");
    }
    fn font_file_row(&mut self, _ui: &mut egui::Ui) {
        self.hooks.push("font_file_row");
    }
    fn colour_vision_samples(&mut self, _ui: &mut egui::Ui, _mode: ColorVision) {
        self.hooks.push("colour_vision_samples");
    }
}

/// One frame of the page on its own, with `events`.
fn page_frame(ctx: &egui::Context, host: &mut NoAppHost, events: Vec<egui::Event>) {
    registry::clear_handles();
    host.hooks.clear();
    crate::test_support::raw_frame(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 2400.0))),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| appearance_page(ui, host),
    );
}

/// Clicks the control published as `handle`.
fn click(ctx: &egui::Context, host: &mut NoAppHost, handle: &str) {
    let at = registry::rect_of(handle).map(|rect| rect.center()).or_else(|| registry::handle_at(handle));
    let at = at.unwrap_or_else(|| panic!("{handle} is published"));
    page_frame(ctx, host, pointer(at, true));
    page_frame(ctx, host, pointer(at, false));
}

fn drawn() -> (egui::Context, NoAppHost) {
    let ctx = crate::test_support::context();
    let mut host = NoAppHost::default();
    for _ in 0..3 {
        page_frame(&ctx, &mut host, Vec::new());
    }
    (ctx, host)
}

#[test]
fn fields_are_the_keys_the_settings_are_stored_under() {
    let value = serde_json::to_value(AppearanceSettings::default()).unwrap();
    let mut keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
    let mut fields = FIELDS.to_vec();
    keys.sort_unstable();
    fields.sort_unstable();
    assert_eq!(keys, fields, "every stored key is listed in FIELDS, and only those");
}

/// The defaults are SolidCraft's, so a host that starts from them starts where SolidCraft does.
#[test]
fn the_defaults_are_the_settings_a_fresh_install_starts_from() {
    let d = AppearanceSettings::default();
    assert_eq!((d.theme.as_str(), d.theme_day.as_str(), d.theme_night.as_str()), ("dark", "light", "dark"));
    assert_eq!((d.accent.as_str(), d.ui_font.as_str()), ("", ""), "the theme's accent and the built-in font");
    assert_eq!(d.color_vision, ColorVision::Off);
    assert_eq!(d.ui_scale, 1.0);
    assert!(UI_SCALE.contains(&d.ui_scale) && UI_SCALE_PRESETS.contains(&d.ui_scale));
    assert!(ACCENTS.iter().all(|hex| solidcraft_theme::parse_accent(hex).is_some()));
    let saved = serde_json::json!({"theme": "light", "ui_scale": 1.25, "color_vision": "a mode from a newer release"});
    let read: AppearanceSettings = serde_json::from_value(saved).unwrap();
    assert_eq!((read.theme.as_str(), read.ui_scale, read.color_vision), ("light", 1.25, ColorVision::Off), "missing keys keep their defaults");
    assert_eq!(read.theme_night, "dark");
}

/// Every word the page reads is in the shared catalogue, so a host has it in every language the
/// kit has it: the ids the page names, the colour vision modes and the policy note.
#[test]
fn the_pages_words_are_in_the_shared_catalogue() {
    let english: serde_json::Map<String, serde_json::Value> = serde_json::from_str(solidcraft_ui_text::SHARED_ENGLISH).unwrap();
    let source = include_str!("prefs_appearance_page.rs");
    let mut ids: Vec<&str> = source.split("tr_by_id(\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
    assert!(ids.len() > 10 && ids.contains(&"ui.theme") && ids.contains(&"ui.colour_vision_mode"), "the page's ids are read: {ids:?}");
    ids.extend(ColorVision::ALL.map(|mode| mode.label_id()));
    ids.push("policy.set_by_organization");
    let missing: Vec<&&str> = ids.iter().filter(|id| !english.contains_key(**id)).collect();
    assert!(missing.is_empty(), "not in crates/ui-text/locales/en.json: {missing:?}");
}

#[test]
fn a_slot_never_follows_the_system_even_when_the_host_knows_it() {
    let known = |_: &str| true;
    let s = AppearanceSettings { theme: SYSTEM_THEME.into(), theme_day: SYSTEM_THEME.into(), theme_night: SYSTEM_THEME.into(), ..Default::default() };
    assert_eq!((s.slot(false, known), s.slot(true, known)), ("light", "dark"));
    assert_eq!((s.active_theme(false, known), s.active_theme(true, known)), ("light", "dark"));
    assert_eq!(theme_slot(SYSTEM_THEME, "gruvbox-dark", false, known), "light");
    assert_eq!(theme_slot("akari", SYSTEM_THEME, true, known), "dark");
}

#[test]
fn the_day_and_night_themes_fall_back_to_their_base_and_never_to_system() {
    let known = |id: &str| id == "gruvbox-dark";
    let mut s =
        AppearanceSettings { theme: SYSTEM_THEME.into(), theme_day: "removed".into(), theme_night: "gruvbox-dark".into(), ..Default::default() };
    assert!(s.follows_system());
    assert_eq!((s.slot(false, known), s.slot(true, known)), ("light", "gruvbox-dark"));
    assert_eq!((s.active_theme(false, known), s.active_theme(true, known)), ("light", "gruvbox-dark"));
    s.theme_night = SYSTEM_THEME.into();
    assert_eq!(s.slot(true, known), "dark", "following the system cannot follow itself");
    s.theme = "gruvbox-dark".into();
    assert!(!s.follows_system());
    assert_eq!(s.active_theme(true, known), "gruvbox-dark");
    assert_eq!(
        AppearanceSettings { accent: "#22c55e".into(), ..Default::default() }.accent_colour(),
        Some(egui::Color32::from_rgb(0x22, 0xc5, 0x5e))
    );
    assert_eq!(AppearanceSettings::default().accent_colour(), None, "no accent: the theme's");
}

#[test]
fn taking_changes_keeps_what_the_host_changed_meanwhile() {
    let before = AppearanceSettings::default();
    let edited = AppearanceSettings { accent: "#ef4444".into(), ui_scale: 1.5, ..before.clone() };
    let mut host = AppearanceSettings { theme: "light".into(), ui_font: "Host Sans".into(), ..before.clone() };
    host.take_changes(&before, &edited);
    assert_eq!(host, AppearanceSettings { theme: "light".into(), ui_font: "Host Sans".into(), accent: "#ef4444".into(), ui_scale: 1.5, ..before });
}

#[test]
fn the_ui_scale_is_applied_within_its_range_and_zoom_shortcuts_step_it() {
    let ctx = crate::test_support::context();
    // The context takes a new zoom factor at the start of the next frame.
    let applied = |scale: f32| {
        crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| apply_ui_scale(ui.ctx(), scale));
        crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |_| {});
        ctx.zoom_factor()
    };
    assert_eq!(applied(1.25), 1.25);
    assert_eq!(applied(9.0), *UI_SCALE.end(), "a scale past the range is applied at its end");
    assert_eq!(applied(f32::NAN), *UI_SCALE.end(), "an unusable scale changes nothing");
    let mut scale = 2.45;
    let zoom_in = egui::Event::Key {
        key: egui::Key::Plus,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
    };
    crate::test_support::raw_frame(&ctx, egui::RawInput { events: vec![zoom_in], ..Default::default() }, |ui| zoom_shortcuts(ui.ctx(), &mut scale));
    assert_eq!(scale, *UI_SCALE.end(), "Ctrl/Cmd + stops at the largest scale");
}

#[test]
fn the_page_draws_the_hosts_rows_in_their_places() {
    let (_ctx, host) = drawn();
    assert_eq!(
        host.hooks,
        ["theme_picker", "theme_rows", "view_rows", "theme_file_rows", "scale_preview", "font_family_row", "font_file_row", "colour_vision_samples"]
    );
    assert!(registry::rect_of("prefs:accent:theme").is_some() && registry::rect_of("prefs:scale").is_some());
    assert!(registry::rect_of("prefs:color_vision").is_some(), "the colour vision segments are published");
    assert_eq!(host.sets, 0, "drawing alone writes nothing back");
}

#[test]
fn rows_the_host_does_not_offer_are_left_out() {
    let ctx = crate::test_support::context();
    let mut host = NoAppHost { missing: vec!["theme", "accent", "ui_font", "color_vision"], ..Default::default() };
    page_frame(&ctx, &mut host, Vec::new());
    assert_eq!(host.hooks, ["view_rows", "theme_file_rows", "scale_preview"]);
    assert!(registry::rect_of("prefs:accent:theme").is_none() && registry::rect_of("prefs:color_vision").is_none());
    assert!(registry::rect_of("prefs:scale").is_some());
}

#[test]
fn a_click_writes_the_change_back_once_onto_the_hosts_settings() {
    let (ctx, mut host) = drawn();
    click(&ctx, &mut host, "prefs:accent:#22c55e");
    assert_eq!(host.appearance.accent, "#22c55e");
    click(&ctx, &mut host, "prefs:scale_preset:125");
    assert_eq!(host.appearance.ui_scale, 1.25);
    assert_eq!(host.sets, 2, "one write for each change");
    click(&ctx, &mut host, "prefs:accent:theme");
    assert_eq!(host.appearance.accent, "", "the theme's own accent again");
    // The host's own rows change the theme on the frame the page changes the scale: both stay.
    host.picks = Some("light");
    click(&ctx, &mut host, "prefs:scale_preset:150");
    assert_eq!((host.appearance.theme.as_str(), host.appearance.ui_scale), ("light", 1.5));
}

#[test]
fn a_theme_that_keeps_its_own_accent_disables_the_row() {
    struct OwnAccent(NoAppHost);
    impl AppearanceHost for OwnAccent {
        fn appearance(&self) -> AppearanceSettings {
            self.0.appearance()
        }
        fn set_appearance(&mut self, settings: AppearanceSettings) {
            self.0.set_appearance(settings);
        }
        fn accent_accepted(&self) -> bool {
            false
        }
    }
    let ctx = crate::test_support::context();
    let mut host = OwnAccent(NoAppHost::default());
    for _ in 0..2 {
        registry::clear_handles();
        crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| appearance_page(ui, &mut host));
    }
    let at = registry::rect_of("prefs:accent:#22c55e").map(|rect| rect.center()).unwrap_or_else(|| panic!("the presets are shown"));
    for pressed in [true, false] {
        crate::test_support::raw_frame(&ctx, egui::RawInput { events: pointer(at, pressed), ..Default::default() }, |ui| {
            appearance_page(ui, &mut host)
        });
    }
    assert_eq!(host.0.appearance.accent, "", "a disabled preset does nothing");
}

const PAGES: &[Page<NoAppHost>] = &[Page::Host(HostPage {
    icon: Icon::Kit("prefs_appearance"),
    label: "prefs.structure.appearance",
    group: None,
    handle: "test:page:appearance",
    scroll: true,
    draw: appearance_page::<NoAppHost>,
    defaults: appearance_defaults::<NoAppHost>,
})];

fn window_frame(ctx: &egui::Context, host: &mut NoAppHost) {
    registry::clear_handles();
    let options = Options {
        id: egui::Id::unique(("test_appearance_window", "appearance")),
        prefix: "test_appearance",
        labels: Labels {
            title: "Preferences",
            icon: "settings",
            ok: "OK",
            cancel: "Cancel",
            apply: "Apply",
            restore_defaults_hint: "Reset this page",
        },
        sidebar_footer: None,
        above_page: None,
    };
    crate::test_support::raw_frame(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))),
            focused: true,
            ..Default::default()
        },
        |ui| {
            show(ui.ctx(), host, PAGES, &options, |_| {});
        },
    );
}

#[test]
fn the_window_search_finds_the_pages_rows_and_restore_defaults_resets_them() {
    let ctx = crate::test_support::context();
    let mut host = NoAppHost::default();
    host.window.open_at(0, PAGES.len());
    host.window.filter = "vision".into();
    for _ in 0..3 {
        window_frame(&ctx, &mut host);
    }
    let (_, _, hits) = settings_search::nav(&ctx);
    let labels: Vec<&str> = hits.iter().map(|hit| hit.label.as_str()).collect();
    // The kit's test catalogue has no Appearance words: the row's label reads as its id.
    assert!(labels.iter().any(|label| label.contains("vision")), "search finds the colour vision row: {labels:?}");
    host.appearance = AppearanceSettings { theme: "light".into(), ui_scale: 2.0, ..Default::default() };
    appearance_defaults(&mut host);
    assert_eq!(host.appearance, AppearanceSettings::default(), "Restore Defaults resets every shared setting");
}
