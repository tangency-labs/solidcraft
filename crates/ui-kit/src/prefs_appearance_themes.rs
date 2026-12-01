//! The Appearance page's themes: the theme browser a host gets by default (Light and Dark, then the
//! built-in, imported and plugin theme files by name; one theme, or a Day and a Night theme that
//! follow the operating system), the rules that say which theme is in use, and
//! [`apply_appearance`], which puts a host's [`AppearanceSettings`] into effect. What only a host
//! has (its imported themes, their options' values, a theme file it follows, its file dialogs)
//! comes through [`AppearanceHost`].
use crate::BackingTooltipExt as _;
use crate::prefs_appearance::{AppearanceSettings, SYSTEM_THEME, apply_ui_scale};
use crate::prefs_appearance_page::AppearanceHost;
use crate::theme_files::{OptionValue, ThemeFile};
use crate::{ThemeGlyph as Glyph, ThemeSegment};
use egui::Ui;
use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;
use solidcraft_ui_text::tr_by_id;
use std::collections::BTreeMap;

/// The modes the browser lists before the theme files, `(id, English label)`.
const MODES: [(&str, &str); 2] = [("dark", "Dark"), ("light", "Light")];

/// What the host does with a theme file, asked from the browser ([`AppearanceHost::theme_action`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeAction {
    /// Import… (or a click on the Import tile): choose a theme file and import it.
    Import,
    /// Paste theme, from the Import tile's menu: import the theme file text on the clipboard.
    Paste,
    /// Export…, from a card's menu: save the theme as a complete file.
    Export,
    /// Remove, from an imported theme's card menu.
    Remove,
}

impl ThemeAction {
    /// The action's name: `import`, `paste`, `export` or `remove`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Paste => "paste",
            Self::Export => "export",
            Self::Remove => "remove",
        }
    }
}

/// A theme's tone and contrast, as the browser's filters sort it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classification {
    pub dark: bool,
    pub high: bool,
}

/// Interim traits until themes declare tone and contrast in a later file-contract change.
/// Use the resolved thumbnail ground and primary ink. 20:1 reserves High contrast for
/// near-maximal text/background contrast: four shipped palettes measure 21:1, while
/// every other shipped palette is at most 16.006:1. No theme ids are special-cased.
pub fn theme_traits(t: &Tokens) -> Classification {
    let linear = solidcraft_color::srgb::decode8;
    let luminance = 0.2126 * linear(t.dialog_footer.r()) + 0.7152 * linear(t.dialog_footer.g()) + 0.0722 * linear(t.dialog_footer.b());
    Classification { dark: luminance < 0.5, high: solidcraft_theme::contrast_ratio(t.form_ink, t.dialog_footer) >= 20.0 }
}

/// Every theme the browser offers, as `(id, name)`: Light and Dark first, then the built-in,
/// imported (`custom`) and plugin theme files together by name, ignoring case (#8637).
pub fn theme_choices(custom: &[ThemeFile]) -> Vec<(String, String)> {
    let modes = MODES.iter().map(|(id, label)| ((*id).to_string(), solidcraft_ui_text::tr_label(label).to_string()));
    // Built-in names are UI labels; a custom theme keeps the name its author gave it.
    let builtins = crate::theme_files::builtin().iter().map(|t| (t.id.clone(), solidcraft_ui_text::tr_label(&t.name).to_string()));
    let custom = custom.iter().map(|t| (t.id.clone(), t.name.clone()));
    let plugins = crate::theme_files::plugin_theme_choices().into_iter();
    let mut choices: Vec<_> = modes.chain(builtins).chain(custom).chain(plugins).collect();
    choices.sort_by_cached_key(|(id, name)| {
        let rank = match id.as_str() {
            "light" => 0,
            "dark" => 1,
            _ => 2,
        };
        let name = if rank < 2 { String::new() } else { name.to_lowercase() };
        (rank, name, id.clone())
    });
    choices
}

/// The day (`night` false) or night theme's id; one `custom` does not know falls back to the base
/// of its slot ([`crate::prefs_appearance::theme_slot`]).
pub fn slot_id<'a>(settings: &'a AppearanceSettings, custom: &[ThemeFile], night: bool) -> &'a str {
    settings.slot(night, |id| crate::theme_files::find(id, custom).is_some())
}

/// The id of the theme in use while the operating system is dark (`system_dark`) or light.
pub fn active_id<'a>(settings: &'a AppearanceSettings, custom: &[ThemeFile], system_dark: bool) -> &'a str {
    settings.active_theme(system_dark, |id| crate::theme_files::find(id, custom).is_some())
}

/// Whether the theme `id` (a mode or a theme file's id) is dark: a theme file's base, else Dark.
pub fn theme_dark(id: &str, custom: &[ThemeFile]) -> bool {
    crate::theme_files::find(id, custom).map_or(id == "dark", |f| f.base.is_dark())
}

/// The theme file in use: a theme file the host follows first, then the one the settings name
/// (for the operating system's `system_dark` while they follow it); `None` for Light and Dark.
pub fn theme_file_in_effect<'a>(
    settings: &AppearanceSettings,
    custom: &'a [ThemeFile],
    followed: Option<&'a ThemeFile>,
    system_dark: bool,
) -> Option<&'a ThemeFile> {
    followed.or_else(|| crate::theme_files::find(active_id(settings, custom, system_dark), custom))
}

/// Whether the accent applies over the theme `file`: a theme file with `accepts_accent`, or the
/// built-in Light and Dark (`None`).
pub fn accent_accepted(file: Option<&ThemeFile>) -> bool {
    file.is_none_or(|f| f.accepts_accent)
}

/// The accent over the theme `file`: the settings' when it reads as a colour and the theme takes
/// one; `None` keeps the theme's. The setting is kept for a theme that does.
pub fn accent_in_effect(settings: &AppearanceSettings, file: Option<&ThemeFile>) -> Option<egui::Color32> {
    accent_accepted(file).then(|| settings.accent_colour()).flatten()
}

/// What [`apply_appearance`] put into effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppliedAppearance {
    /// Whether the theme in use is dark.
    pub dark: bool,
    /// Whether the visuals were set again this frame ([`solidcraft_theme::apply`]).
    pub restyled: bool,
}

/// The palette last resolved by [`apply_appearance`], with what it was resolved from.
#[derive(Clone)]
struct Resolved {
    file: ThemeFile,
    values: BTreeMap<String, OptionValue>,
    tokens: Tokens,
}

const RESOLVED: &str = "sc_appearance_resolved_theme";

/// Where [`apply_appearance`] keeps the appearance it last asked of each native window.
const WINDOW_THEME: &str = "sc_appearance_window_theme";

/// Tells the native window which appearance to take (#8983): the operating system's while the
/// theme follows it (`follows_system`, with no theme file followed), otherwise the theme's own
/// (`dark`), so the title bar matches. egui's own window sync (`Options::sync_window_theme`) went
/// by the egui theme, which [`solidcraft_theme::apply`] always sets to light or dark. A macOS
/// window told to be light stays light and no longer reports the system appearance changing, so a
/// theme following the system never turned with it. `last` is the appearance last asked of the
/// window: it is told again only when that changes.
pub fn sync_window_theme(ctx: &egui::Context, follows_system: bool, dark: bool, last: &mut Option<egui::SystemTheme>) {
    let window = if follows_system {
        egui::SystemTheme::SystemDefault
    } else if dark {
        egui::SystemTheme::Dark
    } else {
        egui::SystemTheme::Light
    };
    if *last != Some(window) {
        ctx.options_mut(|o| o.sync_window_theme = false);
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(window));
        *last = Some(window);
    }
}

/// Puts `settings` into effect, once a frame, for a host without palettes of its own: the theme in
/// use ([`theme_file_in_effect`]: the `followed` file, or the one the settings name for the
/// operating system's `system_dark`, among the built-in, `custom` and plugin themes) with the
/// option values `values` gives for it, its dark or light, the accent where the theme takes one,
/// colour vision, the native window's appearance ([`sync_window_theme`]: the system's while the
/// settings follow it and no file is `followed`) and the interface scale ([`apply_ui_scale`]).
/// The visuals are set again, and the window told, only when what they follow changed. A host
/// takes the zoom shortcuts into its scale itself ([`crate::prefs_appearance::zoom_shortcuts`]).
/// SolidCraft applies the same rules with its own per-tab palettes and icon colours, and calls
/// [`sync_window_theme`] itself.
pub fn apply_appearance(
    ctx: &egui::Context,
    settings: &AppearanceSettings,
    custom: &[ThemeFile],
    followed: Option<&ThemeFile>,
    system_dark: bool,
    values: impl FnOnce(&ThemeFile) -> BTreeMap<String, OptionValue>,
) -> AppliedAppearance {
    let file = theme_file_in_effect(settings, custom, followed, system_dark);
    let dark = file.map_or_else(|| theme_dark(active_id(settings, custom, system_dark), custom), |f| f.base.is_dark());
    let palette = file.map(|file| {
        let values = values(file);
        let id = egui::Id::unique(RESOLVED);
        let cached = ctx.data(|d| d.get_temp::<Resolved>(id)).filter(|r| r.file == *file && r.values == values);
        let tokens = cached.map_or_else(
            || {
                let tokens = crate::theme_files::resolve_with(file, &values);
                ctx.data_mut(|d| d.insert_temp(id, Resolved { file: file.clone(), values, tokens }));
                tokens
            },
            |r| r.tokens,
        );
        solidcraft_theme::Custom { dark: file.base.is_dark(), tokens }
    });
    let mut changed = solidcraft_theme::set_custom(palette);
    changed |= solidcraft_theme::set_accent(accent_in_effect(settings, file));
    let restyled = changed || solidcraft_theme::is_dark() != dark || solidcraft_theme::vision() != settings.color_vision;
    if restyled {
        solidcraft_theme::set_dark(dark);
        solidcraft_theme::set_vision(settings.color_vision);
        solidcraft_theme::apply(ctx);
    }
    // `apply` above pins egui's theme to light or dark; the window keeps following the system.
    let key = egui::Id::unique((WINDOW_THEME, ctx.viewport_id()));
    let mut window = ctx.data(|d| d.get_temp::<egui::SystemTheme>(key));
    let asked = window;
    sync_window_theme(ctx, settings.follows_system() && followed.is_none(), dark, &mut window);
    if window != asked
        && let Some(window) = window
    {
        ctx.data_mut(|d| d.insert_temp(key, window));
    }
    apply_ui_scale(ctx, settings.ui_scale);
    AppliedAppearance { dark, restyled }
}

/// The palette of the theme `id` as the host resolves it: Light's, Dark's, or a theme file's with
/// the host's option values; an unknown id reads as Dark.
fn palette<H: AppearanceHost + ?Sized>(host: &H, id: &str) -> Tokens {
    match id {
        "light" => Tokens::light(),
        "dark" => Tokens::dark(),
        _ => crate::theme_files::find(id, host.custom_themes()).map(|f| host.theme_tokens(f)).unwrap_or_else(Tokens::dark),
    }
}

/// The browser's filters and view, kept by the browser between frames. Only the Day and Night
/// themes are saved preferences.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemePickerState {
    /// Dark (`true`) or light themes only, or both (`None`).
    pub tone: Option<bool>,
    /// High-contrast (`true`) or standard themes only, or both (`None`).
    pub high: Option<bool>,
    /// Imported themes only.
    pub imported: bool,
    /// The grid, rather than the carousel.
    pub grid: bool,
    /// The slot a click fills while the theme follows the system: Night (`true`) or Day.
    pub night: bool,
}

/// One theme of the browser.
#[derive(Clone)]
pub struct ThemeEntry {
    id: String,
    name: String,
    palette: Tokens,
    class: Classification,
    imported: bool,
    options: bool,
}

impl ThemeEntry {
    /// The theme's id: a mode or a theme file's id.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// Whether the theme's card carries the options badge.
    pub fn options_badge(&self) -> bool {
        self.options
    }
}

impl ThemePickerState {
    fn matches(&self, entry: &ThemeEntry, skip: &str) -> bool {
        (skip == "tone" || self.tone.is_none_or(|dark| dark == entry.class.dark))
            && (skip == "contrast" || self.high.is_none_or(|high| high == entry.class.high))
            && (skip == "imported" || !self.imported || entry.imported)
    }

    /// How many of `entries` the filter `group` (`tone`, `contrast` or `imported`) would show at
    /// `value`, with the other filters as they are.
    pub fn count(&self, entries: &[ThemeEntry], group: &str, value: bool) -> usize {
        entries
            .iter()
            .filter(|e| {
                self.matches(e, group)
                    && match group {
                        "tone" => e.class.dark == value,
                        "contrast" => e.class.high == value,
                        _ => e.imported,
                    }
            })
            .count()
    }

    /// Aims the next pick at the Night (`night`) or Day slot, showing the themes of its tone.
    pub fn aim(&mut self, night: bool) {
        self.night = night;
        self.tone = Some(night);
    }
}

/// The browser's themes ([`theme_choices`]) with their palettes as the host resolves them. A theme
/// with options is badged only for a host that edits them ([`AppearanceHost::has_theme_options`]).
pub fn theme_entries<H: AppearanceHost + ?Sized>(host: &H) -> Vec<ThemeEntry> {
    let custom = host.custom_themes();
    let edits_options = host.has_theme_options();
    theme_choices(custom)
        .into_iter()
        .map(|(id, name)| {
            let palette = palette(host, &id);
            let class = theme_traits(&palette);
            let imported = custom.iter().any(|f| f.id == id);
            let options = edits_options
                && crate::theme_files::find(&id, custom)
                    .is_some_and(|f| !crate::theme_options::offered(f, crate::theme_options::PROVIDERS).is_empty());
            ThemeEntry { id, name, palette, class, imported, options }
        })
        .collect()
}

/// Puts `id` in the Night (`night`) or Day theme of `settings`.
pub fn fill_slot(settings: &mut AppearanceSettings, night: bool, id: &str) {
    if night {
        settings.theme_night = id.to_owned();
    } else {
        settings.theme_day = id.to_owned();
    }
}

/// One theme, or the Day and Night themes following the system (`follow`). Following starts with
/// the theme in use in the slot of its tone; one theme again is the theme in use now, for the
/// operating system's `dark`.
pub fn switch_mode<H: AppearanceHost + ?Sized>(host: &mut H, follow: bool, dark: bool) {
    if follow == host.appearance().follows_system() {
        return;
    }
    host.stop_following_theme_file();
    let mut settings = host.appearance();
    if follow {
        let id = settings.theme.clone();
        let night = theme_traits(&palette(host, &id)).dark;
        fill_slot(&mut settings, night, &id);
        settings.theme = SYSTEM_THEME.into();
        host.set_appearance(settings);
    } else {
        let id = active_id(&settings, host.custom_themes(), dark).to_owned();
        host.select_theme(&id);
    }
}

/// A click on the theme `id`: while the theme follows the system it fills the aimed slot
/// (`night`), otherwise it is the theme.
pub fn choose<H: AppearanceHost + ?Sized>(host: &mut H, night: bool, id: &str) {
    let mut settings = host.appearance();
    if settings.follows_system() {
        fill_slot(&mut settings, night, id);
        host.set_appearance(settings);
    } else {
        host.stop_following_theme_file();
        host.select_theme(id);
    }
}

/// The theme browser ([`AppearanceHost::theme_picker`]'s default): one theme or Day and Night,
/// Import (when the host imports themes), the filters, and the themes as a carousel or a grid. Like
/// the other preferences, a choice applies at once.
pub fn theme_picker<H: AppearanceHost + ?Sized>(host: &mut H, ui: &mut Ui) {
    if crate::settings_search::suppress_chrome(ui) {
        picker_contents(host, ui);
        return;
    }
    // The page scroller's host can be wider than its clipped content well. Give the
    // picker its real visible width, and never propagate a child's horizontal growth.
    let start = ui.next_widget_position();
    let width = ui.available_width().min((ui.clip_rect().right() - start.x).max(0.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("theme_picker_content")
            .max_rect(egui::Rect::from_min_size(start, egui::vec2(width, ui.available_height())))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_width(width);
    picker_contents(host, &mut child);
    ui.allocate_exact_size(egui::vec2(width, child.min_size().y), egui::Sense::hover());
}

fn picker_contents<H: AppearanceHost + ?Sized>(host: &mut H, ui: &mut Ui) {
    let key = ui.make_persistent_id("theme_picker_state");
    let mut state = ui.data(|d| d.get_temp::<ThemePickerState>(key)).unwrap_or_default();
    let search = crate::settings_search::suppress_chrome(ui);
    let offered = host.theme_files_offered();
    let mut action = None;
    let mut action_theme = None;
    let t = Tokens::get();
    let dark = host.system_dark(ui.ctx());
    let follows = host.appearance().follows_system();
    let label = tr_by_id("prefs.picker.import");
    let import_width = if offered { crate::ContentWidth::name(ui, label) + t.space_14 + t.space_6 + t.space_10 * 2.0 } else { 0.0 };
    let (mode, import_rect) = crate::theme_toolbar(
        ui,
        "mode",
        import_width,
        t.space_24 * 19.0 + t.space_4,
        |ui| {
            let mode = crate::theme_segments(
                ui,
                "mode",
                &[
                    ThemeSegment::new(tr_by_id("prefs.picker.one"), Glyph::Monitor, None),
                    ThemeSegment::new(tr_by_id("prefs.picker.follow"), Glyph::Contrast, None),
                ],
                Some(usize::from(follows)),
                false,
            );
            if follows {
                crate::settings_inline_note(ui, tr_by_id("prefs.picker.hint"));
            }
            mode
        },
        |ui| {
            if !offered {
                return None;
            }
            let button = crate::theme_import_button(ui, label).backing_on_hover_text(tr_by_id("prefs.theme_import_hint"));
            registry::publish_target("prefs:theme_import", button.rect);
            if button.clicked() {
                action = Some(ThemeAction::Import);
            }
            #[cfg(not(target_arch = "wasm32"))]
            if crate::Menu::context_items(&button, &[crate::Item::action("theme_paste", tr_by_id("prefs.theme_paste"), "paste")]).is_some() {
                action = Some(ThemeAction::Paste);
            }
            Some(button.rect)
        },
    );
    if let Some(index) = mode {
        switch_mode(host, index == 1, dark);
        state.tone = if index == 1 { Some(state.night) } else { None };
    }
    let settings = host.appearance();
    let system = settings.follows_system();
    if system {
        let seen: &H = host;
        let width = (ui.available_width() - t.space_10) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_10;
            for night in [false, true] {
                let id = slot_id(&settings, seen.custom_themes(), night);
                let name = theme_choices(seen.custom_themes()).into_iter().find(|(i, _)| i == id).map(|(_, n)| n).unwrap_or_default();
                let title = if night { tr_by_id("prefs.picker.night") } else { tr_by_id("prefs.picker.day") };
                let aimed = state.night == night;
                let response = crate::theme_slot(
                    ui,
                    &crate::ThemeSlot {
                        title,
                        name: &name,
                        aimed,
                        night,
                        width,
                        hint: if aimed { tr_by_id("prefs.picker.pick") } else { tr_by_id("prefs.picker.change") },
                        sample: crate::ThemeSample::from_tokens(&palette(seen, id)),
                    },
                );
                registry::publish_target(if night { "prefs:theme_slot:night" } else { "prefs:theme_slot:day" }, response.rect);
                if response.clicked() {
                    state.aim(night);
                }
            }
        });
    }
    let entries = theme_entries(host);
    let (filters, view) = crate::theme_toolbar(
        ui,
        "filters",
        (t.space_24 + t.space_10) * 2.0,
        0.0,
        |ui| {
            let mut tone = state.tone;
            let mut high = state.high;
            let mut imported = state.imported;
            if let Some(index) = crate::theme_segments(
                ui,
                "tone",
                &[
                    ThemeSegment::new(tr_by_id("ui.light"), Glyph::Sun, Some(state.count(&entries, "tone", false))),
                    ThemeSegment::new(tr_by_id("ui.dark"), Glyph::Moon, Some(state.count(&entries, "tone", true))),
                ],
                state.tone.map(usize::from),
                false,
            ) {
                let value = Some(index == 1);
                tone = if state.tone == value { None } else { value };
            }
            if let Some(index) = crate::theme_segments(
                ui,
                "contrast",
                &[
                    ThemeSegment::new(tr_by_id("prefs.picker.standard"), Glyph::None, Some(state.count(&entries, "contrast", false))),
                    ThemeSegment::new(tr_by_id("prefs.picker.high"), Glyph::Contrast, Some(state.count(&entries, "contrast", true))),
                ],
                state.high.map(usize::from),
                false,
            ) {
                let value = Some(index == 1);
                high = if state.high == value { None } else { value };
            }
            if crate::theme_segments(
                ui,
                "imported",
                &[ThemeSegment::new(tr_by_id("prefs.picker.imported"), Glyph::None, Some(state.count(&entries, "imported", true)))],
                state.imported.then_some(0),
                false,
            )
            .is_some()
            {
                imported = !state.imported;
            }
            (tone, high, imported)
        },
        |ui| {
            crate::theme_segments(
                ui,
                "view",
                &[
                    ThemeSegment::new(tr_by_id("prefs.picker.carousel"), Glyph::Carousel, None),
                    ThemeSegment::new(tr_by_id("prefs.picker.grid"), Glyph::Grid, None),
                ],
                Some(usize::from(state.grid)),
                true,
            )
        },
    );
    (state.tone, state.high, state.imported) = filters;
    if let Some(index) = view {
        state.grid = index == 1;
    }
    let visible: Vec<_> = entries.iter().filter(|e| search || state.matches(e, "")).collect();
    let following = host.following_theme_file();
    let custom = host.custom_themes();
    let (day_id, night_id) = (slot_id(&settings, custom, false), slot_id(&settings, custom, true));
    let reveal = if system { if state.night { night_id } else { day_id } } else { settings.theme.as_str() };
    let selected_index = visible.iter().position(|e| e.id == reveal);
    let identity = format!("{reveal}:{:?}:{:?}:{}:{}", state.tone, state.high, state.imported, state.grid);
    let reveal_key = ui.make_persistent_id("theme_picker_reveal");
    // The theme in use also comes into view each time the picker does (#11445): Preferences
    // opens, or its page or a cleared search shows it again. Only then: the arrows, the wheel and
    // a drag move the row freely while it stays in view.
    let shown_key = ui.make_persistent_id("theme_picker_shown");
    let pass = ui.ctx().cumulative_pass_nr();
    let returning = ui.data_mut(|d| {
        let returning = d.get_temp::<u64>(shown_key).is_none_or(|last| last.saturating_add(1) < pass);
        d.insert_temp(shown_key, pass);
        returning
    });
    let changed = returning || ui.data(|d| d.get_temp::<String>(reveal_key)).as_ref() != Some(&identity);
    let mut chosen = None;
    let mut card = |ui: &mut Ui, index: usize, width: f32| {
        let Some(e) = visible.get(index) else { return };
        let source = if e.imported { tr_by_id("prefs.imported_file") } else { tr_by_id("prefs.built_in") };
        let note = if e.class.high { solidcraft_ui_text::format("prefs.picker.high_note", &[("source", source)]) } else { source.to_owned() };
        let day = system && day_id == e.id;
        let night = system && night_id == e.id;
        let selected = !following && if system { day || night } else { settings.theme == e.id };
        let response = crate::theme_card(
            ui,
            &crate::ThemeCard {
                name: &e.name,
                note: &note,
                selected,
                day,
                night,
                dark: e.class.dark,
                high: e.class.high,
                options: e.options.then(|| tr_by_id("prefs.theme_options_badge")),
                sample: crate::ThemeSample::from_tokens(&e.palette),
            },
            width,
        );
        let clipped = response.rect.intersect(ui.clip_rect());
        if clipped.is_positive() {
            registry::publish_target(&format!("prefs:theme_tile:{}", e.id), clipped);
            registry::publish_target(&format!("prefs:theme:{}", e.id), clipped);
            if e.options {
                registry::publish_rect(&format!("prefs:theme_options_badge:{}", e.id), clipped);
            }
            if selected && !system {
                registry::publish_target("prefs:theme", clipped);
            }
        }
        if response.clicked() {
            chosen = Some(e.id.clone());
        }
        if !offered {
            return;
        }
        let mut menu = vec![crate::Item::action("theme_export", solidcraft_ui_text::tr_label("Export…"), "export")];
        if e.imported {
            let mut remove = crate::Item::action("theme_remove", solidcraft_ui_text::tr_label("Remove"), "delete");
            remove.danger = true;
            menu.push(remove);
        }
        if let Some(picked) = crate::Menu::context_items(&response, &menu) {
            action = match picked.id.as_str() {
                "theme_export" => Some(ThemeAction::Export),
                "theme_remove" => Some(ThemeAction::Remove),
                _ => None,
            };
            action_theme = Some(e.id.clone());
        }
    };
    if search {
        for index in 0..visible.len() {
            card(ui, index, t.space_24 * 5.0);
        }
    } else if visible.is_empty() {
        crate::theme_empty(ui, tr_by_id("prefs.picker.empty"), tr_by_id("prefs.picker.clear"), || {
            state.tone = None;
            state.high = None;
            state.imported = false;
        });
    } else {
        let arrows = crate::PageLabels { previous: tr_by_id("prefs.appearance.previous_themes"), next: tr_by_id("prefs.appearance.next_themes") };
        crate::theme_browser(
            ui,
            "appearance_theme_picker",
            visible.len(),
            state.grid,
            changed.then_some(selected_index).flatten(),
            &arrows,
            &mut card,
        );
    }
    ui.data_mut(|d| {
        d.insert_temp(key, state.clone());
        d.insert_temp(reveal_key, identity);
    });
    host.theme_browser_drawn(import_rect, (!search).then_some(state.night));
    if let Some(id) = chosen {
        choose(host, state.night, &id);
    }
    if let Some(action) = action {
        host.theme_action(ui, action, action_theme);
    }
}
