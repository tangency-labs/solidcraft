//! The Appearance page of Preferences: the theme, the accent, the interface scale and font, and
//! colour vision. The page reads and writes the host's [`AppearanceSettings`] through
//! [`AppearanceHost`]. The theme browser ([`crate::prefs_appearance_themes`]), the scale's live
//! preview and the colour vision figures ([`crate::prefs_appearance_figures`]) are the kit's, over
//! what the host has (its imported themes, a followed theme file, its file dialogs); what only a
//! host can draw (its installed fonts, its own view settings, its theme options) comes from the
//! host's hooks, each in its place on the page. It publishes its controls to the widget registry
//! like every kit page, and the search finds its rows by their labels.
use crate::BackingTooltipExt as _;
use crate::prefs_appearance::*;
use crate::prefs_appearance_themes::ThemeAction;
use crate::theme_files::ThemeFile;
use egui::Ui;
use solidcraft_theme::{ColorVision, Tokens};
use solidcraft_ui_registry as registry;

/// What the Appearance page needs from its host: the settings, read and written as a whole, which
/// rows the host can honour, which an organization's policy sets, and the parts of the page the
/// host draws itself. Rows and policies are named by the keys of [`FIELDS`] (`theme`, `accent`,
/// `ui_scale`, `ui_font`, `color_vision`).
pub trait AppearanceHost {
    /// The settings as they are now.
    fn appearance(&self) -> AppearanceSettings;
    /// Replaces the settings with `settings`. The page calls this only when one of its own controls
    /// changed a setting, with the host's settings of that moment and the page's change on them.
    fn set_appearance(&mut self, settings: AppearanceSettings);
    /// Whether the host puts the setting `key` into effect; the page leaves out the rows of the
    /// others (a host that has one theme only says no to `theme`). Every key is offered by
    /// default, but the font chooser is the host's own: a host that does not draw
    /// [`Self::font_family_row`] and [`Self::font_file_row`] must say no to `ui_font`, or the page
    /// shows an empty Font row.
    fn offers(&self, _key: &str) -> bool {
        true
    }
    /// Whether an organization's policy sets `key`: its row is shown disabled, with a note.
    fn locked(&self, _key: &str) -> bool {
        false
    }
    /// A tag drawn at the page heading, if the host has one.
    fn heading_tag(&self) -> Option<fn(&mut Ui)> {
        None
    }
    /// The language the scale presets' percentages are written in: the host's language preference.
    fn language(&self) -> String {
        solidcraft_ui_text::language().to_owned()
    }
    /// How many themes the theme browser lists, for the Theme section's heading: by default the
    /// kit's browser's ([`crate::prefs_appearance_themes::theme_choices`]).
    fn theme_count(&self) -> Option<usize> {
        Some(crate::prefs_appearance_themes::theme_choices(self.custom_themes()).len())
    }
    /// The theme browser at the top of the Theme section (disabled while `theme` is locked). It
    /// writes the host's `theme`, `theme_day` and `theme_night` itself. By default the kit's
    /// ([`crate::prefs_appearance_themes::theme_picker`]): Light, Dark, the built-in theme files,
    /// the host's imported ones ([`Self::custom_themes`]) and the plugins' themes.
    fn theme_picker(&mut self, ui: &mut Ui) {
        crate::prefs_appearance_themes::theme_picker(self, ui);
    }
    /// The themes the host imported, which the browser lists beside the built-in and plugin ones.
    fn custom_themes(&self) -> &[ThemeFile] {
        &[]
    }
    /// The palette of the theme file `file` with the host's values of its options; by default its
    /// options' declared defaults.
    fn theme_tokens(&self, file: &ThemeFile) -> Tokens {
        crate::theme_files::resolve(file)
    }
    /// Whether the operating system is dark now, for the Day and Night themes: by default what the
    /// window toolkit says, else whether the theme in use is dark.
    fn system_dark(&self, ctx: &egui::Context) -> bool {
        ctx.system_theme().map_or_else(solidcraft_theme::is_dark, |theme| theme == egui::Theme::Dark)
    }
    /// Whether a theme file the host follows is on: the browser then shows no theme as chosen.
    fn following_theme_file(&self) -> bool {
        false
    }
    /// Turns the theme `id` on (a mode or a theme file's id), from the browser. By default it sets
    /// `theme`; a host also turns its own dark or light with it.
    fn select_theme(&mut self, id: &str) {
        let mut settings = self.appearance();
        settings.theme = id.to_owned();
        self.set_appearance(settings);
    }
    /// Stops following a theme file, when one is chosen in the browser; the chosen theme takes over.
    fn stop_following_theme_file(&mut self) {}
    /// Whether the host imports, exports and removes theme files ([`Self::theme_action`]): the
    /// browser then shows Import, and Export and Remove in a theme's menu.
    fn theme_files_offered(&self) -> bool {
        false
    }
    /// Imports, pastes, exports (`theme`, or the theme in use) or removes (`theme`, an imported
    /// one) a theme file: the file dialogs and the clipboard are the host's.
    fn theme_action(&mut self, _ui: &mut Ui, _action: ThemeAction, _theme: Option<String>) {}
    /// Where the browser drew its Import tile this frame (a host takes files dropped there as
    /// themes), and the slot a pick fills while the theme follows the system (`night`; `None`
    /// while the page is searched).
    fn theme_browser_drawn(&mut self, _import_tile: Option<egui::Rect>, _night: Option<bool>) {}
    /// Rows under the theme browser: the options of the theme in use, say.
    fn theme_rows(&mut self, _ui: &mut Ui) {}
    /// Whether the host's [`Self::theme_rows`] edit a theme's options: the browser then badges the
    /// themes that have options. Without it no theme is badged, as nothing would edit them.
    fn has_theme_options(&self) -> bool {
        false
    }
    /// Rows of the host's own at the top of the view section, above the accent: its view's
    /// background, its logo.
    fn view_rows(&mut self, _ui: &mut Ui) {}
    /// Whether the host has [`Self::view_rows`]: the section is then "Viewport and logo"; without
    /// them it holds the accent under "Color".
    fn has_view_rows(&self) -> bool {
        false
    }
    /// Whether the theme in use takes an accent; when it does not, the accent row is disabled
    /// and says why.
    fn accent_accepted(&self) -> bool {
        true
    }
    /// Rows under the accent: a theme file the host follows, say.
    fn theme_file_rows(&mut self, _ui: &mut Ui) {}
    /// The live preview beside the interface scale, at the scale being chosen: by default the
    /// kit's ([`crate::prefs_appearance_figures::scale_specimen`]).
    fn scale_preview(&mut self, ui: &mut Ui, scale: f32) {
        crate::prefs_appearance_figures::scale_specimen(ui, scale);
    }
    /// The interface font's chooser (disabled while `ui_font` is locked). It writes the host's
    /// `ui_font` itself. Empty by default: a host without it says no to `ui_font` ([`Self::offers`]).
    fn font_family_row(&mut self, _ui: &mut Ui) {}
    /// The buttons beside the font chooser: choose a font file, go back to the built-in font.
    fn font_file_row(&mut self, _ui: &mut Ui) {}
    /// Figures under the colour vision mode, drawn in `mode`, the mode being chosen: by default the
    /// status colours and what the modes recolour ([`crate::prefs_appearance_figures`]).
    fn colour_vision_samples(&mut self, ui: &mut Ui, mode: ColorVision) {
        crate::prefs_appearance_figures::status_palette_sample(ui, mode);
        // What the modes recolour, in the mode being chosen (#7152): the status chips above keep
        // their colours in every mode.
        crate::prefs_appearance_figures::colour_vision_sample(ui, &Tokens::get_in(mode));
    }
}

/// Restore Defaults for the Appearance page's shared settings. A host with rows of its own on the
/// page resets those too.
pub fn appearance_defaults<H: AppearanceHost>(host: &mut H) {
    host.set_appearance(AppearanceSettings::default());
}

/// Draws the Appearance page. The settings are read once and edited on a copy; a change is written
/// back once, after the frame's rows, onto the host's settings of that moment, so the host sees one
/// change per frame at most and keeps what its own rows changed meanwhile.
pub fn appearance_page<H: AppearanceHost>(ui: &mut Ui, host: &mut H) {
    let before = host.appearance();
    let mut s = before.clone();
    let t = Tokens::get();
    crate::settings_page(ui, |ui| {
        crate::settings_heading_with_tag(
            ui,
            solidcraft_ui_text::tr_by_id("prefs.structure.appearance"),
            solidcraft_ui_text::tr_by_id("prefs.structure.appearance_note"),
            host.heading_tag(),
        );
        theme(host, ui);
        view(&mut s, host, ui, &t);
        scale(&mut s, host, ui);
        colour_vision(&mut s, host, ui, &t);
    });
    if s != before {
        let mut now = host.appearance();
        now.take_changes(&before, &s);
        host.set_appearance(now);
    }
}

/// The Theme section: the host's theme browser and the rows under it.
fn theme(host: &mut impl AppearanceHost, ui: &mut Ui) {
    if !host.offers("theme") {
        return;
    }
    let count = host.theme_count().map(|count| solidcraft_ui_text::format("prefs.appearance.theme_count", &[("count", &count.to_string())]));
    crate::settings_section_count(ui, "theme", solidcraft_ui_text::tr_by_id("ui.theme"), count.as_deref(), |ui| {
        let locked = host.locked("theme");
        crate::settings_locked_row(ui, locked, |ui| host.theme_picker(ui));
        host.theme_rows(ui);
    });
}

/// The view section: the host's own view rows, the accent, then the host's theme file rows. A host
/// without view rows has the accent under a neutral heading.
fn view(s: &mut AppearanceSettings, host: &mut impl AppearanceHost, ui: &mut Ui, t: &Tokens) {
    let (key, heading) = if host.has_view_rows() {
        ("viewport_logo", solidcraft_ui_text::tr_by_id("prefs.appearance.viewport_logo"))
    } else {
        ("colour", solidcraft_ui_text::tr_by_id("prefs.appearance.colour"))
    };
    crate::settings_section(ui, key, heading, |ui| {
        crate::settings_form(ui, t.space_24 * 6.0 + t.space_6, |ui| {
            host.view_rows(ui);
            if host.offers("accent") {
                let accepted = host.accent_accepted();
                let locked = host.locked("accent");
                crate::settings_locked_below(ui, locked, |ui| accent_row(&mut s.accent, accepted, ui));
            }
            host.theme_file_rows(ui);
        });
    });
}

/// Accent: the theme's own, a preset, or any colour; a theme that keeps its own shows the row
/// disabled.
fn accent_row(accent: &mut String, accepted: bool, ui: &mut Ui) {
    ui.add_enabled_ui(accepted, |ui| {
        crate::row(ui, solidcraft_ui_text::tr_by_id("prefs.accent"), |ui| {
            let own = accent.is_empty();
            let chip = crate::choice_chip(ui, "accent_theme", solidcraft_ui_text::tr_by_id("prefs.accent_theme"), own);
            registry::publish_target("prefs:accent:theme", chip.rect);
            if chip.clicked() {
                accent.clear();
            }
            // Any other colour: the shared picker, starting from the accent on now.
            let on = solidcraft_theme::parse_accent(accent.as_str()).unwrap_or(Tokens::get().accent);
            let mut rgb = [on.r(), on.g(), on.b()];
            if crate::color_field(ui, &mut rgb).changed() {
                *accent = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
            }
        });
        // The presets wrap on their own lines: a row clips its controls to one line.
        crate::swatch_grid(ui, &ACCENTS, |ui, hex| {
            let Some(color) = solidcraft_theme::parse_accent(hex) else { return };
            let chosen = accent.eq_ignore_ascii_case(hex);
            // Search draws the page unseen first (#15902): that copy takes an id of its own place.
            let id = if ui.is_visible() { egui::Id::unique(("sc_accent", hex)) } else { ui.scope_id().with(("sc_accent", hex)) };
            let swatch = crate::color_swatch(ui, id, color, chosen, hex, ());
            registry::publish_target(&format!("prefs:accent:{hex}"), swatch.rect);
            if swatch.clicked() {
                *accent = (*hex).to_string();
            }
        });
    });
    if !accepted {
        ui.label(egui::RichText::new(solidcraft_ui_text::tr_by_id("prefs.accent_locked")).weak());
    }
}

/// The Scale & text section: the interface scale with its presets and the host's live preview,
/// then the interface font.
fn scale(s: &mut AppearanceSettings, host: &mut impl AppearanceHost, ui: &mut Ui) {
    let (offers_scale, offers_font) = (host.offers("ui_scale"), host.offers("ui_font"));
    if !offers_scale && !offers_font {
        return;
    }
    crate::settings_section(ui, "scale", solidcraft_ui_text::tr_by_id("prefs.scale_text"), |ui| {
        if offers_scale {
            let locked = host.locked("ui_scale");
            let language = host.language();
            crate::settings_pair(
                ui,
                |ui| crate::settings_locked_below(ui, locked, |ui| scale_controls(&mut s.ui_scale, &language, ui)),
                |ui, value| host.scale_preview(ui, value),
            );
        }
        if offers_font {
            crate::divider(ui, "scale_font");
            if !cfg!(target_arch = "wasm32") {
                font_rows(host, ui);
            }
        }
    });
}

/// The interface scale's slider and presets; returns the scale they leave, for the preview.
fn scale_controls(ui_scale: &mut f32, language: &str, ui: &mut Ui) -> f32 {
    crate::settings_form(ui, 0.0, |ui| {
        crate::row(ui, solidcraft_ui_text::tr_by_id("prefs.appearance.interface_scale"), |ui| {
            let response = crate::named_control(ui, solidcraft_ui_text::tr_by_id("prefs.appearance.interface_scale"), |ui| {
                crate::slider(
                    ui,
                    ui_scale,
                    UI_SCALE,
                    crate::Slider { step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() },
                )
            })
            .backing_on_hover_text(solidcraft_ui_text::tr_by_id("prefs.scale_note"));
            registry::publish_target("prefs:scale", response.rect);
        });
    });
    ui.horizontal_wrapped(|ui| {
        let locale = solidcraft_ui_text::Locale::for_language(language);
        for value in UI_SCALE_PRESETS {
            let percent = format!("{:.0}", value * 100.0);
            let chip = crate::button(
                ui,
                locale.format("prefs.structure.scale_percent", &[("percent", &percent)]),
                if (*ui_scale - value).abs() < 0.001 { crate::Button::SmallSelected } else { crate::Button::Small },
            );
            registry::publish_target(&format!("prefs:scale_preset:{percent}"), chip.rect);
            if chip.clicked() {
                *ui_scale = value;
            }
        }
    });
    *ui_scale
}

/// The interface font: the host's chooser and font file buttons, then a specimen in the font.
fn font_rows(host: &mut impl AppearanceHost, ui: &mut Ui) {
    let locked = host.locked("ui_font");
    crate::settings_font_row(ui, solidcraft_ui_text::tr_by_id("prefs.font"), |ui, part| {
        if part == 0 {
            crate::settings_locked_row(ui, locked, |ui| host.font_family_row(ui));
            return;
        }
        ui.add_enabled_ui(!locked, |ui| host.font_file_row(ui));
    });
    ui.scope(|ui| crate::font_specimen(ui, solidcraft_ui_text::tr_by_id("prefs.font_sample")))
        .response
        .backing_on_hover_text(solidcraft_ui_text::tr_by_id("prefs.font_fallback"));
}

/// The Colour vision section: the mode, then the host's figures in the mode being chosen.
fn colour_vision(s: &mut AppearanceSettings, host: &mut impl AppearanceHost, ui: &mut Ui, t: &Tokens) {
    if !host.offers("color_vision") {
        return;
    }
    crate::settings_section(ui, "colour_vision", solidcraft_ui_text::tr_by_id("ui.colour_vision"), |ui| {
        let mode = s.color_vision;
        let locked = host.locked("color_vision");
        crate::settings_locked_below(ui, locked, |ui| {
            crate::settings_form(ui, t.form_label_width, |ui| {
                let label = solidcraft_ui_text::tr_by_id("ui.colour_vision_mode");
                crate::settings_row_help(ui, label, solidcraft_ui_text::tr_by_id("prefs.appearance.colour_vision_help"), |ui| {
                    let modes = ColorVision::ALL;
                    let labels: Vec<_> = modes.iter().map(|m| solidcraft_ui_text::tr_by_id(m.label_id())).collect();
                    let mut selected = modes.iter().position(|m| *m == mode).unwrap_or(0);
                    if crate::settings_segments(ui, label, &mut selected, &labels)
                        && let Some(chosen) = modes.get(selected)
                    {
                        s.color_vision = *chosen;
                    }
                    if let Some(rect) = registry::rect_of(&format!("dialog:segments:{label}")) {
                        registry::publish_target("prefs:color_vision", rect);
                    }
                    for each in ColorVision::ALL {
                        if let Some(at) = registry::handle_at(&format!("dialog:{label}:{}", solidcraft_ui_text::tr_by_id(each.label_id()))) {
                            registry::publish_handle(&format!("prefs:color_vision:{}", each.id()), at);
                        }
                    }
                });
            });
        });
        host.colour_vision_samples(ui, s.color_vision);
        if s.color_vision != mode {
            ui.ctx().request_repaint();
        }
    });
}
