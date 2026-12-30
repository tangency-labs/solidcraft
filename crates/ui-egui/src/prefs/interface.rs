//! Appearance and Layout settings composition, using shared controls and previews.
use super::*;
use crate::ui_kit::prefs_appearance::AppearanceSettings;
use crate::ui_kit::prefs_appearance_page::AppearanceHost;
use crate::ui_kit::prefs_appearance_themes::ThemeAction;

/// Renders the Appearance preferences page: the kit's page (theme and its browser, accent, scale
/// and font, colour vision, figures), with SolidCraft's imported themes, theme options, view rows,
/// followed theme file, fonts and file dialogs through its hooks.
pub(super) fn appearance(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::prefs_appearance_page::appearance_page(ui, app);
}

/// The Appearance page's shared settings are the kit's ([`AppearanceSettings`]): SolidCraft keeps
/// them in its preferences under the same keys, beside its own Appearance settings, so the saved
/// file and `ui.prefs` are as they were. The theme browser and the figures are the kit's, over
/// SolidCraft's imported themes, option values, followed theme file and file dialogs; the rest of
/// the page is SolidCraft's: the theme options, the 3D view's background, colours and logo, the
/// followed theme file's row, and the installed fonts and font files.
impl AppearanceHost for SolveApp {
    fn appearance(&self) -> AppearanceSettings {
        let p = &self.preferences;
        AppearanceSettings {
            color_vision: p.color_vision,
            theme: p.theme.clone(),
            theme_day: p.theme_day.clone(),
            theme_night: p.theme_night.clone(),
            ui_font: p.ui_font.clone(),
            ui_scale: p.ui_scale,
        }
    }
    fn set_appearance(&mut self, settings: AppearanceSettings) {
        let AppearanceSettings { color_vision, theme, theme_day, theme_night, ui_font, ui_scale } = settings;
        let p = &mut self.preferences;
        p.color_vision = color_vision;
        p.theme = theme;
        p.theme_day = theme_day;
        p.theme_night = theme_night;
        p.ui_font = ui_font;
        p.ui_scale = ui_scale;
    }
    /// The organization's policy sets the theme, the followed theme file and the interface font.
    fn locked(&self, key: &str) -> bool {
        self.policy.locks(key)
    }
    fn heading_tag(&self) -> Option<fn(&mut egui::Ui)> {
        Some(crate::settings_profiles::tag)
    }
    fn language(&self) -> String {
        self.preferences.language.clone()
    }
    /// The colour theme (#2255) is the kit's browser: Dark, Light, System, the built-in theme files
    /// and the imported ones, with Import…, Export… (the theme on now as a complete file, to start
    /// a new one from) and Remove (an imported theme). Like the other preferences, a choice
    /// applies at once.
    fn custom_themes(&self) -> &[crate::theme_files::ThemeFile] {
        &self.preferences.custom_themes
    }
    /// A theme file's palette with the values of its options saved in the preferences.
    fn theme_tokens(&self, file: &crate::theme_files::ThemeFile) -> Tokens {
        resolved_theme(&self.preferences, file)
    }
    /// The host's own reading of the desktop first (`prefs::system_dark`), then the tone last seen.
    fn system_dark(&self, ctx: &egui::Context) -> bool {
        system_dark(self, ctx).unwrap_or_else(|| self.prefs_window.system_theme_dark.unwrap_or(self.ui.dark))
    }
    fn following_theme_file(&self) -> bool {
        !self.prefs_window.follow.path(&self.preferences.theme_follow).is_empty()
    }
    /// Dark or light follows the theme at once.
    fn select_theme(&mut self, id: &str) {
        select_theme(self, id);
    }
    fn stop_following_theme_file(&mut self) {
        stop_following(self);
    }
    fn theme_files_offered(&self) -> bool {
        true
    }
    /// Import… and Export… through the app's file dialogs, Paste theme from the clipboard, Remove
    /// from the imported themes.
    fn theme_action(&mut self, ui: &mut egui::Ui, action: ThemeAction, theme: Option<String>) {
        theme_action(self, ui, Some(action.id()), theme);
    }
    /// A file dropped on the Import tile is a theme (#8226); an import fills the aimed slot.
    fn theme_browser_drawn(&mut self, import_tile: Option<egui::Rect>, night: Option<bool>) {
        if let Some(rect) = import_tile {
            self.prefs_window.import_tile = Some(rect);
        }
        if let Some(night) = night {
            self.prefs_window.theme_picker_night = night;
        }
    }
    /// The theme's options, then the plugin effects that are on, each with an Off switch.
    fn theme_rows(&mut self, ui: &mut egui::Ui) {
        theme_options_row(self, ui);
        crate::plugins::effects_on(self, ui);
    }
    /// The theme options row edits a theme's options, so the browser badges the themes with some.
    // Nearly every theme has options now (the accent), so the browser no longer badges the ones that do.
    fn view_rows(&mut self, ui: &mut egui::Ui) {
        viewport_rows(self, ui);
    }
    fn has_view_rows(&self) -> bool {
        true
    }
    /// A theme file another tool writes, reloaded when it changes (#7573); or the organization's
    /// (the `ThemeFile` policy), which the person cannot change. A locked `Theme` locks it too, so a
    /// file cannot override the organization's theme.
    fn theme_file_rows(&mut self, ui: &mut egui::Ui) {
        let locked = self.policy.locks("theme") || self.policy.locks("theme_follow");
        crate::policy::row(ui, locked, |ui| follow_row(self, ui));
    }
    fn scale_preview(&mut self, ui: &mut egui::Ui, scale: f32) {
        super::figures::scale_specimen(ui, scale);
    }
    fn font_family_row(&mut self, ui: &mut egui::Ui) {
        ui_font_row(self, ui);
    }
    fn font_file_row(&mut self, ui: &mut egui::Ui) {
        font_file_buttons(self, ui);
    }
    /// Whether the letters' edges are smoothed (#2648).
    fn text_rows(&mut self, ui: &mut egui::Ui) {
        let label = tr!("prefs.text_smoothing");
        // Room for the label and its help icon in every language.
        let t = Tokens::get();
        let label_width = t.form_label_width.max(ui_kit::ContentWidth::label(ui, label) + t.space_24);
        ui_kit::settings_form(ui, label_width, |ui| {
            ui_kit::settings_row_help(ui, label, tr!("prefs.text_smoothing_help"), |ui| {
                let labels = [tr!("prefs.text_smoothing_on"), tr!("prefs.text_smoothing_off")];
                let mut selected = usize::from(!self.preferences.text_smoothing);
                let shown = ui.scope(|ui| ui_kit::settings_segments(ui, label, &mut selected, &labels));
                crate::scenario::publish_target("prefs:text_smoothing", shown.response.rect);
                if shown.inner {
                    self.preferences.text_smoothing = selected == 0;
                }
            });
        });
    }
    fn colour_vision_samples(&mut self, ui: &mut egui::Ui, mode: solidcraft_theme::ColorVision) {
        super::figures::status_palette_sample(ui, mode);
        // What the modes recolour, in the mode being chosen (#7152): the status chips above keep
        // their colours in every mode.
        super::figures::colour_vision_sample(ui, &solidcraft_theme::Tokens::get_in(mode));
    }
}

/// The 3D view's rows of the Appearance page, above the accent: the view in the theme's colours,
/// or the Light or Dark theme's (#4146), its background, a picture behind the model, the logo and
/// the width of the edge under the pointer.
fn viewport_rows(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    // The view's background: the theme's gradient, one colour of the user's (#7688), or a
    // gradient of the user's, top colour then bottom, with an optional colour halfway (#9230).
    let label = tr!(app, "prefs.viewport_background");
    let labels = [tr!("prefs.viewport_background_theme"), tr!("prefs.viewport_background_colour"), tr!("prefs.viewport_background_gradient")];
    let segments_width = (labels.iter().map(|label| ui_kit::ContentWidth::name(ui, label)).fold(0.0, f32::max) + t.space_16) * labels.len() as f32;
    let label_width = (t.space_24 * 6.0 + t.space_6).min(ui.available_width() * 0.6);
    let available = (ui.available_width() - label_width - t.space_14).max(0.0);
    let narrow = available < segments_width + t.control_height + t.space_6 + t.space_24 * 4.0 + ui.spacing().item_spacing.x * 2.0;
    let colour_controls = |ui: &mut egui::Ui, app: &mut SolveApp| {
        let enabled = app.preferences.viewport_background.is_some();
        let mut rgb = app.preferences.viewport_background.unwrap_or([255, 255, 255]);
        ui.add_enabled_ui(enabled, |ui| {
            let response = ui_kit::color_field(ui, &mut rgb);
            crate::scenario::publish_target("prefs:viewport_background_picker", response.rect);
            if response.changed() {
                app.preferences.viewport_background = Some(rgb);
            }
        });
        let saved = app.preferences.viewport_background;
        let key = ui.make_persistent_id("appearance_background_hex");
        let (last, mut hex) = ui
            .data(|data| data.get_temp::<(Option<[u8; 3]>, String)>(key))
            .unwrap_or_else(|| (saved, crate::dialogs_appearance::hex(saved.unwrap_or([255, 255, 255]))));
        if last != saved {
            hex = crate::dialogs_appearance::hex(saved.unwrap_or([255, 255, 255]));
        }
        ui.add_enabled_ui(saved.is_some(), |ui| {
            ui_kit::settings_control_width(ui, t.space_24 * 4.0, |ui| {
                let response = ui_kit::cell_editor(ui, key.with("edit"), &mut hex, tr!(app, "color.hex_hint"), false);
                crate::scenario::publish_target("prefs:viewport_background_hex", response.rect);
                if response.changed()
                    && let Some(colour) = crate::dialogs_appearance::parse_color(&json!(hex))
                {
                    app.preferences.viewport_background = Some(colour);
                }
            });
        });
        ui.data_mut(|data| data.insert_temp(key, (app.preferences.viewport_background, hex)));
    };
    let shown = ui_kit::row(ui, label, |ui| {
        let prefs = &mut app.preferences;
        let mut selected = match (prefs.viewport_background, prefs.viewport_background_bottom) {
            (None, _) => 0,
            (Some(_), None) => 1,
            (Some(_), Some(_)) => 2,
        };
        if ui_kit::settings_segments(ui, label, &mut selected, &labels) {
            let top = prefs.viewport_background.unwrap_or([255, 255, 255]);
            prefs.viewport_background = (selected > 0).then_some(top);
            prefs.viewport_background_bottom = (selected == 2).then(|| prefs.viewport_background_bottom.unwrap_or(top));
        }
        if !narrow && app.preferences.viewport_background_bottom.is_none() {
            colour_controls(ui, app);
        }
        ui.is_visible()
    });
    if narrow && shown && app.preferences.viewport_background_bottom.is_none() {
        ui_kit::below_row_control(ui, label, ui.available_width(), |ui| {
            ui.horizontal_wrapped(|ui| {
                // The row under the control keeps no gap of its own (#33482).
                ui.spacing_mut().item_spacing.x = t.space_6;
                colour_controls(ui, app)
            });
        });
    }
    // The gradient's colours on a line of their own, top to bottom: next to the segments
    // they would not fit. Under the control column, wrapping onto more lines when the
    // dialog is narrow, so the bottom colour and the middle option stay in reach.
    let prefs = &mut app.preferences;
    if let (Some(top), Some(bottom)) = (&mut prefs.viewport_background, &mut prefs.viewport_background_bottom) {
        ui_kit::below_row_control(ui, label, ui.available_width(), |ui| {
            ui.horizontal_wrapped(|ui| {
                // The row under the control keeps no gap of its own: the colours and the option
                // stood against each other (#33482).
                ui.spacing_mut().item_spacing.x = t.space_6;
                let part = |name: &str, rect: egui::Rect| crate::scenario::publish_target(&format!("prefs:viewport_gradient:{name}"), rect);
                part("top", ui_kit::color_field(ui, top).rect);
                // The middle colour starts halfway between the two.
                let mut middle = prefs.viewport_background_middle.is_some();
                let option = ui_kit::checkbox(ui, tr!("prefs.viewport_background_middle"), &mut middle)
                    .backing_on_hover_text(tr!("prefs.viewport_background_middle_tip"));
                part("middle_option", option.rect);
                if option.changed() {
                    let halfway = std::array::from_fn(|k| ((u16::from(top[k]) + u16::from(bottom[k])) / 2) as u8);
                    prefs.viewport_background_middle = middle.then_some(halfway);
                }
                if let Some(middle) = &mut prefs.viewport_background_middle {
                    part("middle", ui_kit::color_field(ui, middle).rect);
                }
                part("bottom", ui_kit::color_field(ui, bottom).rect);
            })
        });
    }
    let label = tr!(app, "prefs.appearance.viewport_colours");
    ui_kit::row(ui, label, |ui| {
        let views = crate::theme::ViewportTheme::ALL;
        let labels = [tr!(app, "prefs.appearance.theme_own"), tr!(app, "ui.light"), tr!(app, "ui.dark")];
        let mut selected = views.iter().position(|v| *v == app.preferences.viewport_theme).unwrap_or(0);
        if ui_kit::settings_segments(ui, label, &mut selected, &labels)
            && let Some(view) = views.get(selected)
        {
            app.preferences.viewport_theme = *view;
        }
        for (view, caption) in views.into_iter().zip(labels) {
            if let Some(at) = crate::scenario::handle_at(&format!("dialog:{label}:{caption}")) {
                let id = view.id();
                crate::scenario::publish_handle(&format!("prefs:viewport_theme:{id}"), at);
                crate::scenario::publish_handle(&format!("dialog:{}:{}", tr!(app, "prefs.viewport"), app.tr_by_id(view.label_id())), at);
            }
        }
    });
    // A picture of the user's behind the model.
    let label = tr!(app, "prefs.background_image");
    ui_kit::row(ui, label, |ui| {
        let response = ui_kit::button(ui, tr!(app, "prefs.background_choose"), ui_kit::Button::Normal);
        crate::scenario::publish_target("prefs:background_choose", response.rect);
        if response.clicked() {
            let session = app.prefs_window.session();
            app.pick_open_for(&["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"], move |app, path| {
                if let Some(path) = path.filter(|_| app.prefs_window.session() == session) {
                    app.preferences.background_image = path;
                }
            });
        }
        if !app.preferences.background_image.is_empty() && ui_kit::button(ui, app.tr_label("Reset"), ui_kit::Button::Ghost).clicked() {
            app.preferences.background_image.clear();
        }
    });
    // The lines across a weld's bead, or its outline alone.
    let label = tr!(app, "prefs.appearance.weld_lines");
    ui_kit::row(ui, label, |ui| {
        let labels = [tr!(app, "prefs.appearance.weld_lines_shown"), tr!(app, "prefs.appearance.weld_lines_hidden")];
        let mut selected = usize::from(!app.preferences.weld_section_lines);
        if ui_kit::settings_segments(ui, label, &mut selected, &labels) {
            app.preferences.weld_section_lines = selected == 0;
        }
    });
    // The logo in the theme's own logo colours or in its accent.
    let label = tr!(app, "prefs.logo");
    ui_kit::row(ui, label, |ui| {
        let labels = [tr!("prefs.logo_theme"), tr!("prefs.logo_accent")];
        let mut selected = usize::from(app.preferences.logo_accent);
        if ui_kit::settings_segments(ui, label, &mut selected, &labels) {
            app.preferences.logo_accent = selected == 1;
        }
    });
    // The width of the edge under the pointer (#22042): 2 pt as before, up to 6 for a thicker hover.
    setting::hover_edge_width(app, ui);
    // The colour of weld beads without one of their own: weld blue, or the user's.
    let label = tr!(app, "prefs.weld_bead_colour");
    ui_kit::settings_row_help(ui, label, tr!(app, "prefs.weld_bead_colour_help"), |ui| {
        let mut rgb = app.preferences.weld_bead_colour.unwrap_or(solidcraft_engine::doc::weld_process::BLUE);
        let response = ui_kit::color_field(ui, &mut rgb);
        crate::scenario::publish_target("prefs:weld_bead_colour", response.rect);
        if response.changed() {
            app.preferences.weld_bead_colour = Some(rgb);
        }
        if app.preferences.weld_bead_colour.is_some() && ui_kit::button(ui, app.tr_label("Reset"), ui_kit::Button::Ghost).clicked() {
            app.preferences.weld_bead_colour = None;
        }
    });
}

/// Renders the Layout & Panels preferences page, configuring interface density, window layout, dock placement, and timeline display style.
pub(super) fn layout(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui_kit::settings_page(ui, |ui| {
        ui_kit::settings_heading_with_tag(
            ui,
            tr!(app, "prefs.structure.layout"),
            tr!(app, "prefs.structure.layout_note"),
            Some(crate::settings_profiles::tag),
        );
        super::panel_layout::show(app, ui);
        // Retain the section key for existing reveal/open callers.
        ui_kit::settings_section(ui, "layout", tr!(app, "prefs.layout_page.window"), |ui| {
            ui_kit::settings_pair(
                ui,
                |ui| {
                    ui_kit::settings_form(ui, t.form_label_width + t.space_16, |ui| {
                        let locked = app.policy.locks("layout");
                        ui_kit::row(ui, tr!(app, "ui.panel_layout.panel_style"), |ui| {
                            crate::policy::row(ui, locked, |ui| {
                                let mut selected = usize::from(app.ui.layout == crate::ui_kit::LayoutMode::Docked);
                                if ui_kit::segmented(
                                    ui,
                                    &mut selected,
                                    &[tr!("ui.layout_floating"), tr!("ui.layout_compact")],
                                    ui_kit::Segments { intrinsic: true, ..Default::default() },
                                ) {
                                    let _ = app.run("view.layout", json!({"mode": if selected == 1 { "compact" } else { "floating" }}));
                                }
                            });
                        });
                        let locked = app.policy.locks("ribbon_labels");
                        ui_kit::row(ui, tr!(app, "prefs.toolbar"), |ui| {
                            crate::policy::row(ui, locked, |ui| {
                                let mut selected = usize::from(!app.preferences.ribbon_labels);
                                if ui_kit::segmented(
                                    ui,
                                    &mut selected,
                                    &[tr!(app, "prefs.labels"), tr!(app, "prefs.icons_only")],
                                    ui_kit::Segments { intrinsic: true, ..Default::default() },
                                ) {
                                    app.preferences.ribbon_labels = selected == 0;
                                }
                            });
                        });
                        let response = setting::legacy_surface_toolbar(app, ui).backing_on_hover_text(tr!(app, "prefs.legacy_surface_toolbar_hint"));
                        crate::scenario::publish_target("prefs:legacy_surface_toolbar", response.rect);
                        // Galleries of small icons beside the panels' large buttons (#6165).
                        ui_kit::row(ui, tr!(app, "prefs.ribbon"), |ui| {
                            let mut selected = usize::from(app.preferences.ribbon_small_icons);
                            if ui_kit::segmented(
                                ui,
                                &mut selected,
                                &[tr!(app, "prefs.ribbon_standard"), tr!(app, "prefs.ribbon_small_icons")],
                                ui_kit::Segments { intrinsic: true, ..Default::default() },
                            ) {
                                app.preferences.ribbon_small_icons = selected == 1;
                            }
                        });
                        // The ribbon's drop-downs as rows or as large icons (#4739, #25167).
                        ui_kit::row(ui, tr!(app, "prefs.menus"), |ui| {
                            let mut selected = usize::from(app.preferences.ribbon_icon_grid);
                            if ui_kit::segmented(
                                ui,
                                &mut selected,
                                &[tr!(app, "prefs.menu_list"), tr!(app, "prefs.menu_grid")],
                                ui_kit::Segments { intrinsic: true, ..Default::default() },
                            ) {
                                app.preferences.ribbon_icon_grid = selected == 1;
                            }
                        });
                        ui_kit::row(ui, tr!(app, "prefs.tooltips"), |ui| {
                            let response = ui_kit::checkbox(ui, tr!(app, "prefs.tooltip_descriptions"), &mut app.preferences.ribbon_help)
                                .backing_on_hover_text(tr!(app, "prefs.tooltip_descriptions_tip"));
                            crate::scenario::publish_target("prefs:ribbon_help", response.rect);
                        });
                        let response = setting::construct_menu_groups(app, ui);
                        crate::scenario::publish_target("prefs:construct_menu_groups", response.rect);
                        ui_kit::row(ui, tr!(app, "prefs.toast_place"), |ui| {
                            let places = [crate::viewport::ToastPlace::Corner, crate::viewport::ToastPlace::Centre];
                            let mut selected = places.iter().position(|p| *p == app.preferences.toast_place).unwrap_or(0);
                            if ui_kit::segmented(
                                ui,
                                &mut selected,
                                &[tr!(app, "prefs.bottom_right"), tr!(app, "prefs.bottom_centre")],
                                ui_kit::Segments { intrinsic: true, ..Default::default() },
                            ) && let Some(place) = places.get(selected)
                            {
                                app.preferences.toast_place = *place;
                            }
                        });
                        let row = tr!(app, "prefs.toast_place");
                        for (label, key) in [("prefs.bottom_right", "corner"), ("prefs.bottom_centre", "centre")] {
                            if let Some(at) = crate::scenario::handle_at(&format!("dialog:{row}:{}", app.tr_by_id(label))) {
                                crate::scenario::publish_handle(&format!("prefs:toast_place:{key}"), at);
                            }
                        }
                        let locked = app.policy.locks("status_bar");
                        locked_layout_check(
                            ui,
                            tr!(app, "prefs.status_bar"),
                            tr!(app, "prefs.status_bar_note"),
                            &mut app.preferences.status_bar,
                            "status_bar",
                            locked,
                        );
                        // The operations under way, with their Cancel, in the view's corner.
                        layout_check(
                            ui,
                            tr!(app, "prefs.operations_panel"),
                            tr!(app, "prefs.operations_panel_note"),
                            &mut app.preferences.operations_panel,
                            "operations_panel",
                        );
                        // The design waits for a file being opened or inserted, as before.
                        layout_check(
                            ui,
                            tr!(app, "prefs.file_operations_wait"),
                            tr!(app, "prefs.file_operations_wait_note"),
                            &mut app.preferences.file_operations_wait,
                            "file_operations_wait",
                        );
                    });
                    ui_kit::LayoutPreview {
                        compact: app.ui.layout == crate::ui_kit::LayoutMode::Docked,
                        labels: app.preferences.ribbon_labels,
                        history_in_browser: app.preferences.history_in_browser,
                    }
                },
                |ui, state| ui_kit::layout_preview(ui, state, tr!("prefs.layout_note")),
            );
            layout_check(
                ui,
                tr!(app, "prefs.keep_work_on_tab_switch"),
                tr!(app, "prefs.keep_work_on_tab_switch_note"),
                &mut app.preferences.keep_work_on_tab_switch,
                "keep_work_on_tab_switch",
            );
            layout_check(
                ui,
                tr!(app, "prefs.remember_toolbar_tab"),
                tr!(app, "prefs.remember_toolbar_tab_note"),
                &mut app.preferences.remember_toolbar_tab,
                "remember_toolbar_tab",
            );
            layout_check(
                ui,
                tr!(app, "prefs.tab_double_click_renames"),
                tr!(app, "prefs.tab_double_click_renames_note"),
                &mut app.preferences.tab_double_click_renames,
                "tab_double_click_renames",
            );
            windows_smooth_window_drag_row(app, ui, WINDOWS_SMOOTH_WINDOW_DRAG_AVAILABLE);
            if super::platform::shown(app, super::platform::Needs::OwnWindowButtons) {
                layout_check(
                    ui,
                    tr!(app, "prefs.show_window_controls"),
                    tr!(app, "prefs.show_window_controls_help"),
                    &mut app.preferences.show_window_controls,
                    "show_window_controls",
                );
            }
            layout_check(
                ui,
                tr!(app, "window_ribbon.ribbon"),
                tr!(app, "window_ribbon.preference_help"),
                &mut app.preferences.pop_out_window_defaults.ribbon,
                "pop_out_ribbon",
            );
            ui.add_enabled_ui(app.preferences.pop_out_window_defaults.ribbon, |ui| {
                layout_check(
                    ui,
                    tr!(app, "window_ribbon.auto_hide"),
                    tr!(app, "window_ribbon.auto_hide_help"),
                    &mut app.preferences.pop_out_window_defaults.ribbon_auto_hide,
                    "pop_out_ribbon_auto_hide",
                );
            });
            layout_check(
                ui,
                tr!(app, "window_panels.other_panels"),
                tr!(app, "window_panels.workspace_panels"),
                &mut app.preferences.pop_out_window_defaults.panels,
                "pop_out_other_panels",
            );
            ui_kit::settings_form(ui, t.form_label_width + t.space_24 * 3.0, |ui| {
                use solidcraft_views::{CardHeaders, TopBar};
                let labels = [tr!(app, "window_options.always"), tr!(app, "window_topbar.edge")];
                ui_kit::settings_row_help(ui, tr!(app, "window_topbar.top_bar"), tr!(app, "window_topbar.preference_help"), |ui| {
                    let options = &mut app.preferences.pop_out_window_defaults;
                    let mut selection = usize::from(options.top_bar == TopBar::Edge);
                    if ui_kit::segmented(ui, &mut selection, &labels, ui_kit::Segments { intrinsic: true, ..Default::default() })
                        && let Some(state) = TopBar::ALL.get(selection)
                    {
                        options.top_bar = *state;
                    }
                });
                let labels = [tr!(app, "window_options.always"), tr!(app, "window_options.on_hover"), tr!(app, "window_options.hidden")];
                ui_kit::settings_row_help(ui, tr!(app, "window_options.card_headers"), tr!(app, "window_options.card_headers_help"), |ui| {
                    let options = &mut app.preferences.pop_out_window_defaults;
                    let mut selection = CardHeaders::ALL.iter().position(|state| *state == options.card_headers).unwrap_or_default();
                    if ui_kit::segmented(ui, &mut selection, &labels, ui_kit::Segments { intrinsic: true, ..Default::default() })
                        && let Some(state) = CardHeaders::ALL.get(selection)
                    {
                        options.card_headers = *state;
                    }
                });
            });
            ui_kit::settings_form(ui, t.form_label_width + t.space_24 * 3.0, |ui| {
                ui_kit::settings_row_help(ui, tr!(app, "window_size.interface_size"), tr!(app, "window_size.default_help"), |ui| {
                    use solidcraft_views::InterfaceSize;
                    let options = &mut app.preferences.pop_out_window_defaults;
                    let labels = InterfaceSize::ALL.map(|size| format!("{}%", u16::from(size)));
                    let labels = labels.each_ref().map(String::as_str);
                    let mut selection = InterfaceSize::ALL.iter().position(|size| *size == options.interface_size).unwrap_or_default();
                    if ui_kit::segmented(ui, &mut selection, &labels, ui_kit::Segments { intrinsic: true, ..Default::default() })
                        && let Some(size) = InterfaceSize::ALL.get(selection)
                    {
                        options.interface_size = *size;
                    }
                });
            });
            layout_check(
                ui,
                tr!(app, "window_options.keep_on_top"),
                tr!(app, "window_options.keep_on_top_help"),
                &mut app.preferences.pop_out_window_defaults.keep_on_top,
                "pop_out_keep_on_top",
            );
        });
        if let Some(rect) = crate::scenario::rect_of(&format!("dialog:section:{}", tr!(app, "prefs.layout_page.window"))) {
            crate::scenario::publish_target(&format!("dialog:section:{}", tr!(app, "prefs.layout")), rect);
        }
        ui_kit::settings_section(ui, "design_tabs", tr!(app, "prefs.layout_page.design_tabs"), |ui| {
            ui_kit::settings_form(ui, t.form_label_width + t.space_24 * 3.0, |ui| {
                ui_kit::settings_row_help(ui, tr!(app, "prefs.design_views_as_tabs"), tr!(app, "prefs.design_views_as_tabs_note"), |ui| {
                    let mut selected = usize::from(!app.preferences.design_views_as_tabs);
                    if ui_kit::segmented(
                        ui,
                        &mut selected,
                        &[tr!(app, "prefs.design_views_tabs"), tr!(app, "prefs.design_views_switcher")],
                        ui_kit::Segments { intrinsic: true, ..Default::default() },
                    ) {
                        app.preferences.design_views_as_tabs = selected == 0;
                    }
                });
            });
            layout_check(
                ui,
                tr!(app, "prefs.show_design_view_switcher"),
                tr!(app, "prefs.show_design_view_switcher_note"),
                &mut app.preferences.show_design_view_switcher,
                "show_design_view_switcher",
            );
            let response = setting::workspace_follows_view(app, ui);
            crate::scenario::publish_target("prefs:workspace_follows_view", response.rect);
            layout_check(
                ui,
                tr!(app, "prefs.clear_view_tabs"),
                tr!(app, "prefs.clear_view_tabs.help"),
                &mut app.preferences.clear_view_tabs,
                "clear_view_tabs",
            );
            layout_check(
                ui,
                tr!(app, "prefs.design_sub_tab_sheets"),
                tr!(app, "prefs.design_sub_tab_sheets_note"),
                &mut app.preferences.design_sub_tab_sheets,
                "design_sub_tab_sheets",
            );
            layout_check(
                ui,
                tr!(app, "prefs.design_sub_tab_render"),
                tr!(app, "prefs.design_sub_tab_render_note"),
                &mut app.preferences.design_sub_tab_render,
                "design_sub_tab_render",
            );
            layout_check(
                ui,
                tr!(app, "prefs.design_reuse_views"),
                tr!(app, "prefs.design_reuse_views_note"),
                &mut app.preferences.design_reuse_views,
                "design_reuse_views",
            );
            layout_check(
                ui,
                tr!(app, "prefs.design_reopen_views"),
                tr!(app, "prefs.design_reopen_views_note"),
                &mut app.preferences.design_reopen_views,
                "design_reopen_views",
            );
        });
        ui_kit::settings_section(ui, "panels", tr!(app, "prefs.layout_page.panels"), |ui| {
            layout_check(
                ui,
                tr!(app, "prefs.live_panel_drag_preview"),
                tr!(app, "prefs.live_panel_drag_preview_help"),
                &mut app.preferences.live_panel_drag_preview,
                "live_panel_drag_preview",
            );
            layout_check(
                ui,
                tr!(app, "prefs.history_in_browser"),
                tr!(app, "prefs.history_in_browser_note"),
                &mut app.preferences.history_in_browser,
                "history_in_browser",
            );
            layout_check(ui, tr!(app, "parts_library.show"), tr!(app, "parts_library.show_help"), &mut app.preferences.library_open, "library_open");
            // The Browser tree panel can be closed from its own host menu; this control brings it
            // back (#16058).
            let browser_label = tr!(app, "prefs.layout_page.browser_tree");
            let browser_help = tr!(app, "prefs.layout_page.browser_tree_note");
            browser_tree_check(ui, app, browser_label, browser_help);
            // The History timeline bar can be closed from its own host menu too; keep a control
            // here to bring it back (#25216).
            let timeline_label = tr!(app, "prefs.layout_page.timeline");
            let timeline_help = tr!(app, "prefs.layout_page.timeline_note");
            timeline_check(ui, app, timeline_label, timeline_help);
            ui_kit::settings_form(ui, t.form_label_width + t.space_24 * 3.0, |ui| {
                ui_kit::settings_row_help(ui, tr!(app, "prefs.history_sketches"), tr!(app, "prefs.history_sketches_note"), |ui| {
                    let mut selected = usize::from(app.preferences.history_sketches == HistorySketches::UnderFeature);
                    if ui_kit::segmented(
                        ui,
                        &mut selected,
                        &[tr!(app, "prefs.history_sketches_in_order"), tr!(app, "prefs.history_sketches_under_feature")],
                        ui_kit::Segments { intrinsic: true, ..Default::default() },
                    ) {
                        app.preferences.history_sketches = if selected == 1 { HistorySketches::UnderFeature } else { HistorySketches::InOrder };
                        // Only a vertical History nests sketches: with the History along the
                        // bottom alone, the choice would show nothing, so the History moves into
                        // the Browser as well.
                        if selected == 1 && !app.preferences.history_in_browser && !crate::panel_runtime::history_at_side(app) {
                            app.preferences.history_in_browser = true;
                            // A closed Browser would leave no History at all; Cancel closes it
                            // again with the rest of the Preferences transaction.
                            if !crate::browser::panel_open(app) {
                                let _ = app.run("view.browser", json!({"visible": true}));
                            }
                        }
                    }
                });
                for (key, label) in [("in_order", "prefs.history_sketches_in_order"), ("under_feature", "prefs.history_sketches_under_feature")] {
                    if let Some(rect) = crate::scenario::rect_of(&format!("dialog:{}:{}", tr!(app, "prefs.history_sketches"), app.tr_by_id(label))) {
                        crate::scenario::publish_target(&format!("prefs:history_sketches:{key}"), rect);
                        crate::scenario::publish_target(&format!("dialog:Sketches:{}", app.tr_by_id(label)), rect);
                    }
                }
                ui_kit::row(ui, tr!(app, "prefs.bodies_folders"), |ui| {
                    let modes = BodiesFolders::ALL;
                    let labels: Vec<_> = modes.iter().map(|m| app.tr_by_id(m.label_id())).collect();
                    let mut selected = modes.iter().position(|m| *m == app.preferences.browser_bodies_folders).unwrap_or(0);
                    if ui_kit::segmented(ui, &mut selected, &labels, ui_kit::Segments { intrinsic: true, ..Default::default() })
                        && let Some(mode) = modes.get(selected)
                    {
                        app.preferences.browser_bodies_folders = *mode;
                    }
                    if let Some(rect) =
                        crate::scenario::rect_of(&format!("dialog:{}:{}", tr!(app, "prefs.bodies_folders"), tr!(app, "prefs.bodies_folders_several")))
                    {
                        crate::scenario::publish_target(&format!("dialog:{}:Several bodies only", tr!(app, "prefs.bodies_folders")), rect);
                    }
                });
            });
            // The History's and the Browser's checkboxes, each group in even columns (#16542).
            check_columns(
                ui,
                app,
                Some(msg!("ui.history_title")),
                &[
                    Check {
                        label: msg!("prefs.layout_page.play_history"),
                        help: msg!("prefs.history_play_button_note"),
                        key: "history_play_button",
                        value: |p| &mut p.history_play_button,
                    },
                    // A design's joints as one button in the History, from the second joint (#8884).
                    Check {
                        label: msg!("prefs.history_group_joints"),
                        help: msg!("prefs.history_group_joints_note"),
                        key: "history_group_joints",
                        value: |p| &mut p.history_group_joints,
                    },
                    // Folds in the History bar, and a folder for a STEP insert's items (#8885).
                    Check {
                        label: msg!("prefs.history_bar_groups"),
                        help: msg!("prefs.history_bar_groups_note"),
                        key: "history_bar_groups",
                        value: |p| &mut p.history_bar_groups,
                    },
                    Check {
                        label: msg!("prefs.layout_page.origin_bodies"),
                        help: msg!("prefs.history_origin_bodies_note"),
                        key: "history_origin_bodies",
                        value: |p| &mut p.timeline_origin_bodies,
                    },
                    // A folder's icon from its features (#12514).
                    Check {
                        label: msg!("prefs.history_folder_kind_icon"),
                        help: msg!("prefs.history_folder_kind_icon_note"),
                        key: "history_folder_kind_icon",
                        value: |p| &mut p.history_folder_kind_icon,
                    },
                    // The History controls' steps (#11430).
                    Check {
                        label: msg!("prefs.history_steps_component"),
                        help: msg!("prefs.history_steps_component_note"),
                        key: "history_steps_component",
                        value: |p| &mut p.history_steps_component,
                    },
                    Check {
                        label: msg!("prefs.history_last_stops_at_component"),
                        help: msg!("prefs.history_last_stops_at_component_note"),
                        key: "history_last_stops_at_component",
                        value: |p| &mut p.history_last_stops_at_component,
                    },
                    // What a feature's menu does with several selected features.
                    Check {
                        label: msg!("prefs.feature_menus_act_on_selection"),
                        help: msg!("prefs.feature_menus_act_on_selection_note"),
                        key: "feature_menus_act_on_selection",
                        value: |p| &mut p.feature_menus_act_on_selection,
                    },
                ],
            );
            check_columns(
                ui,
                app,
                Some(msg!("ui.browser_title")),
                &[
                    Check {
                        label: msg!("prefs.browser_components_open"),
                        help: msg!("prefs.browser_components_open_note"),
                        key: "browser_components_open",
                        value: |p| &mut p.browser_components_open,
                    },
                    // Folders and placements start closed and open only on request (#8768).
                    Check {
                        label: msg!("prefs.browser_rows_start_closed"),
                        help: msg!("prefs.browser_rows_start_closed_note"),
                        key: "browser_rows_start_closed",
                        value: |p| &mut p.browser_rows_start_closed,
                    },
                    Check {
                        label: msg!("prefs.browser_eye_left"),
                        help: msg!("prefs.browser_eye_left_note"),
                        key: "browser_eye_left",
                        value: |p| &mut p.browser_eye_left,
                    },
                    Check {
                        label: msg!("prefs.browser_body_features"),
                        help: msg!("prefs.browser_body_features_note"),
                        key: "browser_body_features",
                        value: |p| &mut p.browser_body_features,
                    },
                    Check {
                        label: msg!("prefs.browser_indent_guides"),
                        help: msg!("prefs.browser_indent_guides_note"),
                        key: "browser_indent_guides",
                        value: |p| &mut p.browser_indent_guides,
                    },
                    Check {
                        label: msg!("prefs.browser_color_tabs"),
                        help: msg!("prefs.browser_color_tabs_note"),
                        key: "browser_color_tabs",
                        value: |p| &mut p.browser_color_tabs,
                    },
                ],
            );
        });
        ui_kit::settings_section(ui, "dialogs", tr!(app, "prefs.dialogs"), |ui| {
            ui_kit::settings_form(ui, t.form_label_width + t.space_24, |ui| {
                ui_kit::row(ui, tr!(app, "prefs.layout_page.ok_cancel"), |ui| {
                    let placements = [crate::ui_kit::DialogButtons::Bottom, crate::ui_kit::DialogButtons::Top];
                    let mut selected = placements.iter().position(|p| *p == app.preferences.dialog_buttons).unwrap_or(0);
                    if ui_kit::segmented(
                        ui,
                        &mut selected,
                        &[tr!(app, "prefs.bottom"), tr!(app, "prefs.top")],
                        ui_kit::Segments { intrinsic: true, ..Default::default() },
                    ) && let Some(placement) = placements.get(selected)
                    {
                        app.preferences.dialog_buttons = *placement;
                    }
                });
                // Handles that don't depend on the language, by the saved value.
                let row = tr!(app, "prefs.layout_page.ok_cancel");
                for (label, key) in [("prefs.bottom", "bottom"), ("prefs.top", "top")] {
                    if let Some(at) = crate::scenario::handle_at(&format!("dialog:{row}:{}", app.tr_by_id(label))) {
                        crate::scenario::publish_handle(&format!("prefs:dialog_buttons:{key}"), at);
                        crate::scenario::publish_handle(&format!("dialog:{}:{}", tr!(app, "prefs.dialog_buttons"), app.tr_by_id(label)), at);
                    }
                }
            });
            layout_check(
                ui,
                tr!(app, "prefs.layout_page.view_corner"),
                tr!(app, "prefs.view_confirm_corner_note"),
                &mut app.preferences.view_confirm_corner,
                "view_confirm_corner",
            );
        });
        ui_kit::settings_section(ui, "toolbar_tabs", tr!(app, "prefs.toolbar_tabs"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for tab in crate::workspace::choosable_tabs() {
                    let label = crate::toolbar::tab_title(app, tab);
                    let on = crate::workspace::tab_turned_on(app, tab);
                    if ui_kit::settings_tab_chip(ui, tab, &label, crate::workspace::tab_icon(tab), on) {
                        crate::workspace::set_tab_shown(app, tab, !on);
                    }
                }
            });
            check_columns(
                ui,
                app,
                None,
                &[
                    Check {
                        label: msg!("prefs.sketch_tab_always"),
                        help: msg!("prefs.sketch_tab_always_note"),
                        key: "sketch_tab_always",
                        value: |p| &mut p.sketch_tab_always,
                    },
                    Check {
                        label: msg!("prefs.layout_page.active_commands"),
                        help: msg!("prefs.persistent_ribbon_pressed_help"),
                        key: "persistent_ribbon_pressed",
                        value: |p| &mut p.persistent_ribbon_pressed,
                    },
                    Check {
                        label: msg!("prefs.ribbon_reveal"),
                        help: msg!("prefs.ribbon_reveal_note"),
                        key: "ribbon_reveal",
                        value: |p| &mut p.ribbon_reveal,
                    },
                    Check {
                        label: msg!("prefs.ribbon_tabs_only"),
                        help: msg!("prefs.ribbon_tabs_only_note"),
                        key: "ribbon_tabs_only",
                        value: |p| &mut p.ribbon_tabs_only,
                    },
                    Check {
                        label: msg!("prefs.layout_page.pinned_menus"),
                        help: msg!("ui.ribbon_menus_skip_pinned"),
                        key: "ribbon_menus_skip_pinned",
                        value: |p| &mut p.ribbon_menus_skip_pinned,
                    },
                    Check {
                        label: msg!("prefs.layout_page.hover_panel_menus"),
                        help: msg!("prefs.layout_page.hover_panel_menus_help"),
                        key: "ribbon_menus_follow_hover",
                        value: |p| &mut p.ribbon_menus_follow_hover,
                    },
                    // Pinned constraints as small cells in the Constrain grid.
                    Check {
                        label: msg!("prefs.pinned_constraints_in_grid"),
                        help: msg!("prefs.pinned_constraints_in_grid_note"),
                        key: "pinned_constraints_in_grid",
                        value: |p| &mut p.pinned_constraints_in_grid,
                    },
                    Check {
                        label: msg!("prefs.command_search_centred"),
                        help: msg!("prefs.command_search_centred_note"),
                        key: "command_search_centred",
                        value: |p| &mut p.command_search_centred,
                    },
                ],
            );
        });
        super::navbar::show(app, ui);
    });
}

/// One box of a [`check_columns`] group: its label and hover help as messages, its handle
/// (`prefs:<key>`), and the preference it turns on and off.
struct Check {
    label: solidcraft_ui_text::Msg,
    help: solidcraft_ui_text::Msg,
    key: &'static str,
    value: fn(&mut Prefs) -> &mut bool,
}

/// Checkboxes in even columns, so they line up instead of wrapping like words (#16542): two
/// columns when the widest label fits twice, one in a narrow window, every cell as wide as its
/// column. A dim caption names the group.
fn check_columns(ui: &mut egui::Ui, app: &mut SolveApp, caption: Option<solidcraft_ui_text::Msg>, checks: &[Check]) {
    use ui_kit::settings_search;

    if settings_search::suppress_chrome(ui) {
        // Search still visits each checkbox to learn its label. Only matches take up a row.
        for check in checks {
            let before = settings_search::hits(ui);
            let mut row = settings_search::detached_child(ui, check.key, false);
            layout_check(&mut row, app.tr(check.label), app.tr(check.help), (check.value)(&mut app.preferences), check.key);
            settings_search::commit_search_child(ui, &row, before);
        }
        return;
    }
    let t = Tokens::get();
    if let Some(caption) = caption {
        ui_kit::settings_inline_note(ui, app.tr(caption));
    }
    let widest = checks.iter().map(|check| ui_kit::ContentWidth::label(ui, app.tr(check.label))).fold(0.0, f32::max)
        + t.space_14
        + t.space_6 * 2.0
        + t.space_16;
    let columns: usize = if ui.available_width() >= widest * 2.0 + t.space_16 { 2 } else { 1 };
    let width = ((ui.available_width() - t.space_16 * (columns - 1) as f32) / columns as f32).max(0.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = t.space_6;
        for row in checks.chunks(columns) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = t.space_16;
                for check in row {
                    ui.allocate_ui_with_layout(egui::vec2(width, t.control_height), egui::Layout::top_down(egui::Align::Min), |ui| {
                        // A cell shrinks to its box unless told otherwise; the full width keeps the columns even.
                        ui.set_min_width(width);
                        let (label, help) = (app.tr(check.label), app.tr(check.help));
                        // The box gets the whole cell: sized to its label alone, a label a fraction wider
                        // at a fractional display scale would end in an ellipsis.
                        check_row(ui, label, help, (check.value)(&mut app.preferences), check.key, false, 0.0);
                    });
                }
            });
        }
    });
}

/// Windows: nothing is drawn while the window is dragged by its title bar, so it moves smoothly
/// (`windows_smooth_window_drag`); drawn only where the choice exists (`available`:
/// [`WINDOWS_SMOOTH_WINDOW_DRAG_AVAILABLE`]). It applies at once: no restart badge.
pub(super) fn windows_smooth_window_drag_row(app: &mut SolveApp, ui: &mut egui::Ui, available: bool) {
    if !available {
        return;
    }
    layout_check(
        ui,
        tr!(app, "prefs.windows_smooth_window_drag"),
        tr!(app, "prefs.windows_smooth_window_drag_help"),
        &mut app.preferences.windows_smooth_window_drag,
        "windows_smooth_window_drag",
    );
}

/// Keep the Browser tree panel reachable from Layout settings. The panel closes from its own host
/// menu, and the window has no other way back (#16058).
fn browser_tree_check(ui: &mut egui::Ui, app: &mut SolveApp, label: &str, help: &str) {
    panel_visibility_check(ui, app, label, help, crate::browser::panel_open(app), "prefs:browser_tree", "view.browser");
}

/// Keep the History timeline bar reachable from Layout settings. The panel closes from its own
/// host menu too (#25216).
fn timeline_check(ui: &mut egui::Ui, app: &mut SolveApp, label: &str, help: &str) {
    panel_visibility_check(ui, app, label, help, crate::timeline::panel_open(app), "prefs:timeline", "view.timeline");
}

fn panel_visibility_check(ui: &mut egui::Ui, app: &mut SolveApp, label: &str, help: &str, mut visible: bool, target: &str, cmd: &str) {
    let t = Tokens::get();
    let width = (ui_kit::ContentWidth::label(ui, label) + t.space_14 + t.space_6 * 2.0 + t.space_16).min(ui.max_rect().width());
    ui.allocate_ui_with_layout(egui::vec2(width.max(0.0), t.control_height), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui_kit::settings_form(ui, 0.0, |ui| {
            ui_kit::row(ui, "", |ui| {
                ui.spacing_mut().item_spacing.x = t.space_6;
                let check_width = (ui.available_width() - t.space_16 - t.space_6).max(0.0);
                let response =
                    ui_kit::settings_control_width(ui, check_width, |ui| ui_kit::checkbox(ui, label, &mut visible).backing_on_hover_text(help));
                crate::scenario::publish_target(target, response.rect);
                ui_kit::help_icon(ui, help);
                if response.changed() {
                    let _ = app.run(cmd, json!({"visible": visible}));
                }
            })
        });
    });
}

/// Keep native checkbox responses and one real search target; guidance stays on hover.
fn layout_check(ui: &mut egui::Ui, label: &str, help: &str, value: &mut bool, key: &str) {
    locked_layout_check(ui, label, help, value, key, false);
}

/// A layout checkbox that an organization's policy can lock: greyed out, with "Set by your organization".
fn locked_layout_check(ui: &mut egui::Ui, label: &str, help: &str, value: &mut bool, key: &str, locked: bool) {
    let t = Tokens::get();
    // A locked row is wider by its "Set by your organization" note.
    let note = if locked { crate::policy::note_width(ui) } else { 0.0 };
    let width = (ui_kit::ContentWidth::label(ui, label) + t.space_14 + t.space_6 * 2.0 + t.space_16 + note).min(ui.max_rect().width());
    ui.allocate_ui_with_layout(egui::vec2(width.max(0.0), t.control_height), egui::Layout::top_down(egui::Align::Min), |ui| {
        check_row(ui, label, help, value, key, locked, note);
    });
}

/// The box, its label and its help icon, in the width `ui` gives them; a locked box is greyed
/// out with "Set by your organization" in the `note` width beside it.
fn check_row(ui: &mut egui::Ui, label: &str, help: &str, value: &mut bool, key: &str, locked: bool, note: f32) {
    let t = Tokens::get();
    ui_kit::settings_form(ui, 0.0, |ui| {
        ui_kit::row(ui, "", |ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            let check_width = (ui.available_width() - t.space_16 - t.space_6 - note).max(0.0);
            let response = crate::policy::row(ui, locked, |ui| {
                ui_kit::settings_control_width(ui, check_width, |ui| ui_kit::checkbox(ui, label, value).backing_on_hover_text(help))
            });
            crate::scenario::publish_target(&format!("prefs:{key}"), response.rect);
            ui_kit::help_icon(ui, help);
        })
    });
}

/// Choose a font file for the interface, or go back to the built-in font.
fn font_file_buttons(app: &mut SolveApp, ui: &mut egui::Ui) {
    if ui_kit::button(ui, tr!(app, "prefs.choose_font"), ui_kit::Button::Normal).clicked() {
        let session = app.prefs_window.session();
        app.pick_open_for(&["ttf", "otf", "ttc"], move |app, path| {
            if let Some(path) = path.filter(|_| app.prefs_window.session() == session) {
                if crate::fonts::ui_font(&path).is_some() {
                    app.preferences.ui_font = path;
                } else {
                    app.set_status(tr!("prefs.font_unreadable"), true);
                }
            }
        });
    }
    if ui_kit::button(ui, app.tr_label("Reset"), ui_kit::Button::Ghost).clicked() {
        app.preferences.ui_font.clear();
    }
}
