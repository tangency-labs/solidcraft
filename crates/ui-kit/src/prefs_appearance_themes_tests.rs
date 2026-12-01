//! The Appearance page's themes and figures with a host that is no app and overrides none of the
//! theme hooks: the kit's theme browser, the theme rules, `apply_appearance`, and the words they
//! read.
use crate::prefs_appearance::*;
use crate::prefs_appearance_page::*;
use crate::prefs_appearance_themes::*;
use crate::test_support::pointer;
use crate::theme_files::ThemeFile;
use solidcraft_theme::ColorVision;
use solidcraft_ui_registry as registry;

/// A host that keeps its settings and imported themes and leaves every theme hook to the kit.
#[derive(Default)]
struct Plain {
    appearance: AppearanceSettings,
    custom: Vec<ThemeFile>,
    view_rows: bool,
    /// Whether its theme rows edit a theme's options.
    options: bool,
    stopped: usize,
}

impl AppearanceHost for Plain {
    fn appearance(&self) -> AppearanceSettings {
        self.appearance.clone()
    }
    fn set_appearance(&mut self, settings: AppearanceSettings) {
        self.appearance = settings;
    }
    fn custom_themes(&self) -> &[ThemeFile] {
        &self.custom
    }
    fn stop_following_theme_file(&mut self) {
        self.stopped += 1;
    }
    fn has_view_rows(&self) -> bool {
        self.view_rows
    }
    fn has_theme_options(&self) -> bool {
        self.options
    }
}

fn imported(name: &str, base: &str, accent: bool) -> ThemeFile {
    crate::theme_files::from_value(&serde_json::json!({"format": "solidcraft-theme/1", "name": name, "base": base, "accepts_accent": accent}))
        .unwrap()
}

fn frame(ctx: &egui::Context, host: &mut Plain, events: Vec<egui::Event>) {
    registry::clear_handles();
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

/// #8637: Light and Dark first, then the theme files by name, ignoring case, imported ones among
/// the others.
#[test]
fn theme_choices_put_the_modes_first_and_the_files_by_name() {
    let mut custom = Vec::new();
    for name in ["Zz last", "aardvark"] {
        crate::theme_files::add(&mut custom, imported(name, "dark", false)).unwrap();
    }
    let choices = theme_choices(&custom);
    let ids: Vec<&str> = choices.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids[..2], ["light", "dark"], "{ids:?}");
    let names: Vec<String> = choices[2..].iter().map(|(_, name)| name.to_lowercase()).collect();
    assert!(names.windows(2).all(|w| w[0] <= w[1]), "{names:?}");
    assert!(names.contains(&"aardvark".to_owned()) && names.contains(&"zz last".to_owned()));
    let host = Plain { custom, ..Default::default() };
    assert_eq!(host.theme_count(), Some(choices.len()), "the Theme heading counts the browser's themes");
}

/// Following the system puts the theme in use in the slot of its tone; a pick fills the aimed
/// slot; one theme again is the theme in use for the system's tone. Each choice stops following
/// a theme file.
#[test]
fn modes_and_picks_keep_the_theme_in_use() {
    let mut host = Plain { appearance: AppearanceSettings { theme: "light".into(), ..Default::default() }, ..Default::default() };
    switch_mode(&mut host, true, true);
    let s = &host.appearance;
    assert_eq!((s.theme.as_str(), s.theme_day.as_str(), s.theme_night.as_str()), (SYSTEM_THEME, "light", "dark"));
    choose(&mut host, true, "light");
    assert_eq!((host.appearance.theme.as_str(), host.appearance.theme_night.as_str()), (SYSTEM_THEME, "light"), "the Night slot takes the pick");
    switch_mode(&mut host, false, true);
    assert_eq!(host.appearance.theme, "light", "one theme again: the Night theme, as the system is dark");
    choose(&mut host, false, "dark");
    assert_eq!(host.appearance.theme, "dark");
    assert_eq!(host.stopped, 3, "leaving and following the system and a pick stop following a theme file");
    let mut state = ThemePickerState::default();
    state.aim(true);
    assert!(state.night && state.tone == Some(true));
}

#[test]
fn the_theme_in_use_and_its_accent_follow_the_rules() {
    let custom = vec![imported("Own accent", "dark", false), imported("Takes one", "light", true)];
    let (own, takes) = (custom[0].id.clone(), custom[1].id.clone());
    let mut s = AppearanceSettings { theme: SYSTEM_THEME.into(), theme_day: takes.clone(), theme_night: own.clone(), ..Default::default() };
    s.accent = "#22c55e".into();
    assert_eq!(theme_file_in_effect(&s, &custom, None, false).map(|f| f.id.as_str()), Some(takes.as_str()));
    assert_eq!(theme_file_in_effect(&s, &custom, None, true).map(|f| f.id.as_str()), Some(own.as_str()));
    assert_eq!(theme_file_in_effect(&s, &custom, custom.get(1), true).map(|f| f.id.as_str()), Some(takes.as_str()), "a followed file wins");
    assert!(accent_in_effect(&s, custom.first()).is_none(), "a theme that keeps its own accent");
    assert_eq!(accent_in_effect(&s, custom.get(1)), s.accent_colour());
    assert_eq!(accent_in_effect(&s, None), s.accent_colour(), "Light and Dark take one");
    assert!(theme_dark("dark", &custom) && !theme_dark("light", &custom) && !theme_dark("removed", &custom));
    assert!(theme_dark(&own, &custom) && !theme_dark(&takes, &custom));
}

#[test]
fn apply_appearance_puts_the_theme_the_accent_and_colour_vision_into_effect() {
    let ctx = crate::test_support::context();
    let custom = vec![imported("Night file", "dark", false)];
    let mut s = AppearanceSettings { theme: "light".into(), accent: "#22c55e".into(), color_vision: ColorVision::Deutan, ..Default::default() };
    let mut applied = None;
    crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        applied = Some(apply_appearance(ui.ctx(), &s, &custom, None, false, |_| Default::default()));
    });
    assert_eq!(applied, Some(AppliedAppearance { dark: false, restyled: true }));
    assert!(!solidcraft_theme::is_dark() && solidcraft_theme::custom().is_none());
    assert_eq!((solidcraft_theme::accent(), solidcraft_theme::vision()), (s.accent_colour(), ColorVision::Deutan));
    crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        applied = Some(apply_appearance(ui.ctx(), &s, &custom, None, false, |_| Default::default()));
    });
    assert_eq!(applied.map(|a| a.restyled), Some(false), "nothing changed: the visuals stay");
    s.theme = custom[0].id.clone();
    crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
        applied = Some(apply_appearance(ui.ctx(), &s, &custom, None, false, |_| Default::default()));
    });
    assert_eq!(applied, Some(AppliedAppearance { dark: true, restyled: true }));
    assert!(solidcraft_theme::is_dark() && solidcraft_theme::custom().is_some_and(|c| c.dark));
    assert_eq!(solidcraft_theme::accent(), None, "the file keeps its own accent; the setting is kept");
    solidcraft_theme::set_custom(None);
    solidcraft_theme::set_accent(None);
    solidcraft_theme::set_vision(ColorVision::Off);
}

/// #8983: while the settings follow the system the native window is told, once, to follow it too
/// (egui's own sync, which would pin it to light or dark, is off); a theme of its own, or a
/// followed theme file, gives the window its tone.
#[test]
fn apply_appearance_leaves_the_window_to_follow_the_system() {
    let ctx = crate::test_support::context();
    let asked = |s: &AppearanceSettings, followed: Option<&ThemeFile>| {
        let out = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
            apply_appearance(ui.ctx(), s, &[], followed, false, |_| Default::default());
        });
        let commands = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
        commands.into_iter().filter_map(|c| if let egui::ViewportCommand::SetTheme(t) = c { Some(t) } else { None }).collect::<Vec<_>>()
    };
    let mut s = AppearanceSettings { theme: SYSTEM_THEME.into(), ..Default::default() };
    assert_eq!(asked(&s, None), vec![egui::SystemTheme::SystemDefault]);
    assert!(!ctx.options(|o| o.sync_window_theme), "egui would tell the window light or dark");
    assert_eq!(asked(&s, None), vec![], "the window is told once");
    let followed = imported("Followed", "dark", true);
    assert_eq!(asked(&s, Some(&followed)), vec![egui::SystemTheme::Dark], "a followed theme file gives the window its tone");
    s.theme = "light".into();
    assert_eq!(asked(&s, None), vec![egui::SystemTheme::Light]);
    assert_eq!(asked(&s, None), vec![]);
    solidcraft_theme::set_custom(None);
    solidcraft_theme::set_accent(None);
    solidcraft_theme::set_vision(ColorVision::Off);
}

/// The options badge marks a theme with options only for a host whose theme rows edit them: a
/// host without an options editor badges none, as nothing on its page would edit them.
#[test]
fn only_a_host_that_edits_theme_options_badges_them() {
    let file = crate::theme_files::from_value(&serde_json::json!({
        "format": "solidcraft-theme/1",
        "name": "With options",
        "base": "dark",
        "options": [{"id": "opacity", "type": "range", "default": 100}]
    }))
    .unwrap();
    let id = file.id.clone();
    let mut host = Plain { custom: vec![file], ..Default::default() };
    let badged = |host: &Plain| theme_entries(host).iter().find(|e| e.id() == id).map(ThemeEntry::options_badge);
    assert_eq!(badged(&host), Some(false), "no options editor, no badge");
    assert!(theme_entries(&host).iter().all(|e| !e.options_badge()), "nor on the built-in themes");
    host.options = true;
    assert_eq!(badged(&host), Some(true), "a host that edits options badges the theme that has some");
}

/// A host that overrides no theme hook gets the kit's browser, without Import, and a click on a
/// theme turns it on; without view rows the accent is under the neutral heading.
#[test]
fn the_default_browser_lists_the_themes_and_a_click_turns_one_on() {
    let ctx = crate::test_support::context();
    let mut host = Plain::default();
    for _ in 0..3 {
        frame(&ctx, &mut host, Vec::new());
    }
    assert!(registry::rect_of("prefs:theme_tile:dark").is_some(), "the theme in use is in view");
    assert!(registry::rect_of("prefs:theme_import").is_none(), "no Import without a host that imports");
    assert!(registry::rect_of("prefs:section:colour:body").is_some() && registry::rect_of("prefs:section:viewport_logo:body").is_none());
    assert!(registry::rect_of("prefs:colour_vision_samples").is_some(), "the kit's colour vision figures");
    let at = registry::rect_of("prefs:theme_tile:light").map(|rect| rect.center()).unwrap_or_else(|| panic!("Light is listed"));
    frame(&ctx, &mut host, pointer(at, true));
    frame(&ctx, &mut host, pointer(at, false));
    assert_eq!(host.appearance.theme, "light");
    host.view_rows = true;
    frame(&ctx, &mut host, Vec::new());
    assert!(registry::rect_of("prefs:section:viewport_logo:body").is_some(), "a host with view rows keeps its heading");
}

/// Every word the browser and the figures read is in the shared catalogue. The ids are the string
/// literals of the three sources, read with `syn` (macro arguments included), so a quote in a
/// comment cannot shift them.
#[test]
fn the_themes_and_figures_words_are_in_the_shared_catalogue() {
    use std::collections::BTreeSet;
    use syn::visit::Visit;

    /// Collects the `prefs.` and `ui.` ids among the string literals it visits.
    #[derive(Default)]
    struct Ids(BTreeSet<String>);

    impl<'ast> Visit<'ast> for Ids {
        fn visit_lit_str(&mut self, lit: &'ast syn::LitStr) {
            let value = lit.value();
            if (value.starts_with("prefs.") || value.starts_with("ui."))
                && value.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
            {
                self.0.insert(value);
            }
        }
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            // A macro's arguments are tokens to syn: read them as expressions where they are.
            let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
            if let Ok(args) = mac.parse_body_with(parser) {
                for arg in &args {
                    self.visit_expr(arg);
                }
            }
        }
    }

    let english: serde_json::Map<String, serde_json::Value> = serde_json::from_str(solidcraft_ui_text::SHARED_ENGLISH).unwrap();
    let mut ids = Ids::default();
    for source in [include_str!("prefs_appearance_themes.rs"), include_str!("prefs_appearance_figures.rs"), include_str!("prefs_appearance_page.rs")]
    {
        ids.visit_file(&syn::parse_file(source).unwrap());
    }
    let ids = ids.0;
    assert!(ids.contains("prefs.picker.import") && ids.contains("ui.axes") && ids.contains("prefs.appearance.colour"), "{ids:?}");
    let missing: Vec<&String> = ids.iter().filter(|id| !english.contains_key(id.as_str())).collect();
    assert!(missing.is_empty(), "not in crates/ui-text/locales/en.json: {missing:?}");
}
