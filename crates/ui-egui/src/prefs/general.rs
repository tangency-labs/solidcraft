//! General preferences, composed from shared settings form blocks.
use super::*;

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_page(ui, |ui| {
        // A long label takes the lines it needs, as on the Navigation, Pen & Touch, Sketch and
        // 3D mouse pages: it used to end in "…" at the page's edge (#29066).
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let t = Tokens::get();
        let labels = t.space_24 * 6.0 + t.space_6;
        ui_kit::settings_heading_with_tag(ui, tr!(app, "prefs.general"), tr!(app, "prefs.general_note"), Some(crate::settings_profiles::tag));
        crate::settings_profiles::section(app, ui);
        ui_kit::settings_section(ui, "language", tr!(app, "ui.language"), |ui| {
            ui_kit::settings_form(ui, labels, |ui| {
                let locked = app.policy.locks("language");
                ui_kit::row(ui, tr!(app, "prefs.interface_language"), |ui| {
                    crate::policy::row(ui, locked, |ui| {
                        ui_kit::settings_control_width(ui, t.space_24 * 11.0 + t.space_16, |ui| {
                            ui_kit::dropdown_menu(
                                ui,
                                "pref_language",
                                &if app.preferences.language == solidcraft_ui_text::SYSTEM {
                                    tr!(app, "prefs.language_system").to_owned()
                                } else {
                                    solidcraft_ui_text::Locale::for_language(&app.preferences.language).display_name().into_owned()
                                },
                                |ui| {
                                    if ui_kit::list_picker(
                                        ui,
                                        solidcraft_ui_text::SYSTEM,
                                        tr!(app, "prefs.language_system"),
                                        app.preferences.language == solidcraft_ui_text::SYSTEM,
                                    )
                                    .clicked()
                                    {
                                        app.preferences.language = solidcraft_ui_text::SYSTEM.into();
                                    }
                                    for locale in crate::i18n::LOCALES {
                                        if ui_kit::list_picker(ui, locale.id, &locale.display_name(), app.preferences.language == locale.id).clicked()
                                        {
                                            app.preferences.language = locale.id.into();
                                        }
                                    }
                                },
                            );
                        })
                    });
                });
            });
        });
        kernel_section(app, ui, labels);
        ui_kit::settings_section(ui, "startup", tr!(app, "ui.on_startup"), |ui| {
            ui_kit::settings_form(ui, labels, |ui| {
                ui_kit::row(ui, tr!(app, "ui.on_startup"), |ui| {
                    let selected = (if app.preferences.show_home_on_startup { tr!(app, "ui.home") } else { tr!(app, "ui.new_design") }).to_string();
                    let choice = ui_kit::dropdown_menu(ui, "pref_startup", &selected, |ui| {
                        for (home, key) in [(true, "ui.home"), (false, "ui.new_design")] {
                            let response =
                                ui_kit::list_picker(ui, key, solidcraft_ui_text::tr_by_id(key), app.preferences.show_home_on_startup == home);
                            crate::scenario::publish_rect(if home { "prefs:startup_home" } else { "prefs:startup_design" }, response.rect);
                            if response.clicked() {
                                app.preferences.show_home_on_startup = home;
                                ui.close();
                            }
                        }
                    });
                    crate::scenario::publish_rect("prefs:startup", choice.rect);
                });
                ui_kit::text(ui, tr!(app, "ui.on_startup_note"), ui_kit::Text::Note("startup"));
            });
        });
        ui_kit::settings_section(ui, "saving", tr!(app, "prefs.saving"), |ui| {
            let locked = app.policy.locks("reopen_designs");
            let reopen = crate::policy::row(ui, locked, |ui| {
                ui_kit::checkbox(
                    ui,
                    tr!(app, "Reopen the designs that were open when SolidCraft was last closed"),
                    &mut app.preferences.reopen_designs,
                )
                .backing_on_hover_text(tr!(app, "prefs.reopen_designs_tip"))
                // Locked by a policy the checkbox is disabled: the help shows then too.
                .backing_on_disabled_hover_text(tr!(app, "prefs.reopen_designs_tip"))
            });
            crate::scenario::publish_target("prefs:reopen_designs", reopen.rect);
            // Only the web app keeps designs in the browser (#10220).
            if app.services.browser_files.is_some() {
                let tip = tr!(app, "prefs.keep_unsaved_in_browser_tip").to_string();
                ui_kit::checkbox(ui, tr!(app, "prefs.keep_unsaved_in_browser"), &mut app.preferences.keep_unsaved_in_browser)
                    .backing_on_hover_text(tip);
                if !app.preferences.keep_unsaved_in_browser {
                    let response = setting::recover_after_browser_leave(app, ui);
                    crate::scenario::publish_target("prefs:recover_after_browser_leave", response.rect);
                }
                if app.preferences.keep_unsaved_in_browser {
                    let tip = tr!(app, "prefs.keep_unsaved_also_asks_tip").to_string();
                    ui_kit::checkbox(ui, tr!(app, "prefs.keep_unsaved_also_asks"), &mut app.preferences.keep_unsaved_also_asks)
                        .backing_on_hover_text(tip);
                }
            }
            setting::save_prompt_one_at_a_time(app, ui).on_hover_text(tr!(app, "prefs.save_prompt_one_at_a_time_help"));
            ui_kit::settings_form(ui, labels, |ui| {
                let shown = ui_kit::settings_row_help(ui, tr!(app, "ui.autosave_every"), solidcraft_ui_text::tr_label("0 turns it off"), |ui| {
                    let number = ui_kit::settings_number(ui, &mut app.autosave_minutes, 0.0..=120.0, 0.5);
                    number.widget_info(|| {
                        let mut info = egui::WidgetInfo::drag_value(ui.is_enabled(), app.autosave_minutes);
                        info.label = Some(tr!(app, "prefs.general.minutes").to_owned());
                        info
                    });
                    crate::scenario::publish_target("prefs:autosave_minutes", number.rect);
                    if number.changed() {
                        set_autosave(app);
                    }
                    ui_kit::settings_inline_note(ui, tr!(app, "prefs.minutes"));
                    ui.is_visible()
                });
                if shown {
                    ui_kit::below_row_control(ui, tr!(app, "ui.autosave_every"), t.space_24 * 10.0 + t.space_16 + t.space_4, |ui| {
                        super::figures::autosave_timeline(ui, app.autosave_minutes)
                    });
                }
            });
        });
        // A collapsed section must draw the target once for the reveal to scroll to it.
        if let Some(reveal) = ui_kit::settings_search::current_reveal(ui.ctx())
            && reveal.page == PAGE_GENERAL
            && reveal.until.is_nan()
            && [tr!(app, "prefs.max_file_size"), tr!(app, "prefs.max_file_size_step"), tr!(app, "prefs.max_file_size_design")]
                .contains(&reveal.label.as_str())
        {
            let id = ui.make_persistent_id("files");
            ui.ctx().data_mut(|data| data.insert_persisted(id, true));
        }
        ui_kit::settings_section(ui, "files", tr!(app, "FILES"), |ui| {
            file_size_rows(app, ui, labels);
            ui.horizontal(|ui| {
                let width = (ui.available_width() - t.space_16 - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    setting::network_locations(app, ui);
                });
                ui_kit::help_icon(ui, tr!(app, "prefs.network_locations_note"));
            });
            if app.preferences.network_locations {
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(t.space_6, t.space_6);
                    for (i, host) in app.preferences.network_hosts.iter().enumerate() {
                        let label = format!("\\\\{host}");
                        let button = ui_kit::settings_chip(
                            ui,
                            &label,
                            ui_kit::SettingsChip {
                                key: Some(host),
                                monospace: true,
                                remove: Some(tr!(app, "prefs.network_host_remove")),
                                ..Default::default()
                            },
                        );
                        crate::scenario::publish_target(&format!("prefs:network_host:{host}:remove"), button.rect);
                        if button.clicked() {
                            remove = Some(i);
                        }
                    }
                });
                if let Some(i) = remove.filter(|i| *i < app.preferences.network_hosts.len()) {
                    app.preferences.network_hosts.remove(i);
                }
            }
            link_folders(app, ui);
            saved_model_compression_row(app, ui, labels);
            ui.horizontal(|ui| {
                let (single, tip) = (tr!(app, "ui.slicer_single_instance").to_string(), tr!(app, "ui.slicer_single_instance_tip").to_string());
                let width = (ui.available_width() - t.space_16 - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui_kit::checkbox(ui, &single, &mut app.preferences.slicer_single_instance).backing_on_hover_text(&tip);
                });
                ui_kit::help_icon(ui, &tip);
            });
            ui.horizontal(|ui| {
                let (only, tip) = (tr!(app, "ui.export_selects_only_body").to_string(), tr!(app, "ui.export_selects_only_body_tip").to_string());
                let width = (ui.available_width() - t.space_16 - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui_kit::checkbox(ui, &only, &mut app.preferences.export_selects_only_body).backing_on_hover_text(&tip);
                });
                ui_kit::help_icon(ui, &tip);
            });
            ui.horizontal(|ui| {
                let (keep, tip) = (tr!(app, "prefs.keep_print_faces").to_string(), tr!(app, "prefs.keep_print_faces_tip").to_string());
                let width = (ui.available_width() - t.space_16 - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let response = ui_kit::checkbox(ui, &keep, &mut app.preferences.keep_print_faces).backing_on_hover_text(&tip);
                    crate::scenario::publish_target("prefs:keep_print_faces", response.rect);
                });
                ui_kit::help_icon(ui, &tip);
            });
            ui_kit::settings_form(ui, labels, |ui| {
                ui_kit::settings_row_help(ui, tr!(app, "prefs.print_face_highlight"), tr!(app, "prefs.print_face_highlight_tip"), |ui| {
                    ui_kit::settings_control_width(ui, t.space_24 * 10.0, |ui| {
                        ui.spacing_mut().interact_size.x = t.space_24 + t.space_16 + t.space_4;
                        ui.spacing_mut().button_padding.x = t.space_4;
                        let response = ui_kit::slider(
                            ui,
                            &mut app.preferences.print_face_highlight,
                            0.0..=1.0,
                            ui_kit::Slider { step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() },
                        );
                        crate::scenario::publish_target("prefs:print_face_highlight", response.rect);
                    });
                });
            });
        });
        ui_kit::settings_section(ui, "freecad", tr!(app, "prefs.freecad_files"), |ui| {
            setting::freecad_history(app, ui);
        });
        ui_kit::settings_section(ui, "cadmpeg", tr!(app, "prefs.cadmpeg_import"), |ui| {
            let cadmpeg = setting::cadmpeg_import(app, ui);
            crate::scenario::publish_target("prefs:cadmpeg_import", cadmpeg.rect);
        });
        ui_kit::settings_section(ui, "cadmpeg_export", tr!(app, "prefs.cadmpeg_export"), |ui| {
            let cadmpeg = setting::cadmpeg_export(app, ui);
            crate::scenario::publish_target("prefs:cadmpeg_export", cadmpeg.rect);
        });
        ui_kit::settings_section(ui, "dialogs", tr!(app, "prefs.dialogs"), |ui| {
            let right_click = setting::right_click_confirms(app, ui);
            crate::scenario::publish_target("prefs:right_click_confirms", right_click.rect);
            let import_options = setting::ask_import_options(app, ui);
            crate::scenario::publish_target("prefs:ask_import_options", import_options.rect);
            let first_letter =
                setting::dialog_first_letter_buttons(app, ui).backing_on_hover_text(tr!(app, "prefs.dialog_first_letter_buttons_help"));
            crate::scenario::publish_target("prefs:dialog_first_letter_buttons", first_letter.rect);
        });
        ui_kit::settings_section(ui, "community", tr!(app, "prefs.community"), |ui| {
            let locked = app.policy.locks("show_donate_button");
            let donate = crate::policy::row(ui, locked, |ui| setting::show_donate_button(app, ui))
                .backing_on_hover_text(tr!(app, "prefs.show_donate_button_help"));
            crate::scenario::publish_target("prefs:show_donate_button", donate.rect);
            let locked = app.policy.locks("show_discord_button");
            let discord = crate::policy::row(ui, locked, |ui| setting::show_discord_button(app, ui))
                .backing_on_hover_text(tr!(app, "prefs.show_discord_button_help"));
            crate::scenario::publish_target("prefs:show_discord_button", discord.rect);
        });
        // The Mac App Store updates the store build itself: no Updates section there.
        if !crate::update::STORE_BUILD {
            ui_kit::settings_section(ui, "updates", tr!(app, "prefs.updates"), |ui| {
                crate::update::prefs_rows(app, ui);
            });
        }
        ui_kit::settings_section(ui, "crash_reports", tr!(app, "prefs.general.crash_reports"), |ui| {
            ui.horizontal(|ui| {
                let count = app.crashes.saved_count();
                let label = tr!("prefs.reports_saved", n = &count.to_string());
                let tone = if count == 0 { ui_kit::SettingsBadgeTone::Neutral } else { ui_kit::SettingsBadgeTone::Warning };
                let badge = ui_kit::settings_state_badge(ui, &label, tone);
                crate::scenario::publish_rect("prefs:crash_count", badge.rect);
                if ui_kit::button(ui, tr!(app, "prefs.crash_reports"), ui_kit::Button::Normal)
                    .backing_on_hover_text(tr!(app, "prefs.crash_reports_note"))
                    .clicked()
                {
                    crate::crash_ui::open(app);
                }
            });
            let accept_failed = setting::accept_failed_features(app, ui);
            crate::scenario::publish_target("prefs:accept_failed_features", accept_failed.rect);
        });
    });
}

/// Preferences › General › File size limits (#4086): the STEP/import and design file limits,
/// in MB. The browser keeps its limits, so there it is a note instead.
fn file_size_rows(app: &mut SolveApp, ui: &mut egui::Ui, labels: f32) {
    use solidcraft_engine::io::limits;
    if !limits::ADJUSTABLE {
        ui.horizontal(|ui| {
            ui_kit::text(ui, tr!(app, "prefs.max_file_size"), ui_kit::Text::Inline);
            ui_kit::help_icon(ui, tr!(app, "prefs.max_file_size_web"));
        });
        return;
    }
    let top = limits::ceiling() / limits::MB;
    let (step, design) = (tr!(app, "prefs.max_file_size_step"), tr!(app, "prefs.max_file_size_design"));
    let (step_caption, design_caption, group) = (tr!(app, "prefs.general.step_import"), tr!(app, "ui.design"), tr!(app, "prefs.max_file_size"));
    let mut help = tr!(app, "prefs.max_file_size_note").to_string();
    if let Some(bytes) = limits::override_bytes() {
        help.push('\n');
        help.push_str(&tr!("prefs.max_file_size_flag", size = &limits::describe(bytes)));
    }
    let t = Tokens::get();
    let rows = [
        (step, step_caption, "prefs:max_step_file_mb", DEFAULT_STEP_MB, &mut app.preferences.max_step_file_mb),
        (design, design_caption, "prefs:max_design_file_mb", DEFAULT_DESIGN_MB, &mut app.preferences.max_design_file_mb),
    ];
    ui_kit::settings_block(ui, group, labels, |ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
            ui.spacing_mut().item_spacing.x = t.space_16 + t.space_4;
            for (label, caption, handle, default, value) in rows {
                let size = limits::describe(value.saturating_mul(limits::MB));
                let unit = tr!("prefs.megabytes");
                let note = if *value >= 1024 { format!("{unit} ({size})") } else { unit.to_owned() };
                let number_width = t.space_24 * 3.0;
                let width = (number_width + t.space_4 + ui_kit::ContentWidth::label(ui, &note))
                    .max(ui_kit::ContentWidth::label(ui, caption))
                    .min(ui.max_rect().width());
                ui.allocate_ui_with_layout(
                    egui::vec2(width, t.control_height + t.space_16 + t.space_4),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = t.space_4;
                        ui_kit::settings_compound_field(ui, label, caption, |ui| {
                            let field = ui
                                .scope(|ui| {
                                    ui.spacing_mut().interact_size.x = number_width;
                                    ui_kit::number_field(ui, value, default..=top, 1.0, "")
                                })
                                .inner
                                .backing_on_hover_text(&help);
                            crate::scenario::publish_rect(handle, field.rect);
                            let size = limits::describe(value.saturating_mul(limits::MB));
                            let note = if *value >= 1024 { format!("{unit} ({size})") } else { unit.to_owned() };
                            ui_kit::settings_inline_note(ui, &note);
                        });
                    },
                );
            }
        });
    });
}

/// Add `folder` to `folders` after trimming whitespace, ignoring empty paths and duplicates.
fn add_linked_file_folder(folders: &mut Vec<String>, folder: Option<String>) -> bool {
    let Some(folder) = folder.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return false;
    };
    let duplicate = folders.iter().any(|existing| existing == &folder || (cfg!(windows) && existing.eq_ignore_ascii_case(&folder)));
    if duplicate {
        return false;
    }
    folders.push(folder);
    true
}

/// The folders linked files load from when a design opens (`linked_file_folders`): each can be
/// added, removed, or all forgotten; a design in one of them that is removed asks again.
fn link_folders(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    // Wrapped, so a narrow window keeps the notes inside the page.
    ui.horizontal_wrapped(|ui| ui_kit::settings_inline_note(ui, tr!(app, "prefs.link_folders_note")));
    if app.preferences.linked_file_folders.is_empty() {
        ui.horizontal_wrapped(|ui| ui_kit::settings_inline_note(ui, tr!(app, "prefs.link_folders_none")));
    } else {
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(t.space_6, t.space_6);
            for (i, folder) in app.preferences.linked_file_folders.iter().enumerate() {
                let chip = ui_kit::SettingsChip {
                    key: Some(folder),
                    monospace: true,
                    remove: Some(tr!(app, "prefs.link_folders_remove")),
                    ..Default::default()
                };
                let button = ui_kit::settings_chip(ui, folder, chip);
                crate::scenario::publish_target(&format!("prefs:link_folder:{i}:remove"), button.rect);
                if button.clicked() {
                    remove = Some(i);
                }
            }
        });
        if let Some(i) = remove.filter(|i| *i < app.preferences.linked_file_folders.len()) {
            app.preferences.linked_file_folders.remove(i);
        }
    }
    ui.horizontal(|ui| {
        let can_browse = !cfg!(target_arch = "wasm32") && app.services.pick_folder.is_some();
        let add = ui.add_enabled_ui(can_browse, |ui| ui_kit::button(ui, tr!(app, "prefs.link_folders_add"), ui_kit::Button::Normal)).inner;
        crate::scenario::publish_target("prefs:link_folders:add", add.rect);
        if add.clicked() {
            let start = app.preferences.linked_file_folders.last().cloned().unwrap_or_default();
            let asked_from = open_snapshot(app);
            app.pick_folder(&start, move |app, folder| {
                // The folder dialog answers late: Preferences may have closed since (Cancel put
                // the list back) or taken a new snapshot (Apply, or closed and opened again). Only
                // the dialog it was asked from takes the folder.
                if asked_from.is_none() || open_snapshot(app) != asked_from {
                    return;
                }
                add_linked_file_folder(&mut app.preferences.linked_file_folders, folder);
            });
        }
        if !app.preferences.linked_file_folders.is_empty() {
            let clear = ui_kit::button(ui, tr!(app, "prefs.link_folders_clear"), ui_kit::Button::Normal);
            crate::scenario::publish_target("prefs:link_folders:clear", clear.rect);
            if clear.clicked() {
                app.preferences.linked_file_folders.clear();
            }
        }
    });
}

/// "Saved model compression": how hard a save compresses the saved model (#19988). An
/// organization's `SavedModelCompression` policy sets it; a pick in the locked row changes nothing.
fn saved_model_compression_row(app: &mut SolveApp, ui: &mut egui::Ui, labels: f32) {
    let t = Tokens::get();
    let locked = app.policy.locks("saved_model_compression");
    // The label and its help icon are wider than the page's label column: this row's is wider,
    // so the label is not cut short.
    ui_kit::settings_form(ui, labels + t.space_24 * 2.0, |ui| {
        ui_kit::settings_row_help(ui, tr!(app, "prefs.saved_model_compression"), tr!(app, "prefs.saved_model_compression_tip"), |ui| {
            crate::policy::row(ui, locked, |ui| {
                ui_kit::settings_control_width(ui, t.space_24 * 8.0 + t.space_8, |ui| {
                    let all = SavedModelCompression::ALL;
                    let mut selected = all.iter().position(|c| *c == app.preferences.saved_model_compression).unwrap_or(1);
                    let options = [
                        tr!(app, "prefs.saved_model_compression.fastest"),
                        tr!(app, "prefs.saved_model_compression.balanced"),
                        tr!(app, "prefs.saved_model_compression.smallest"),
                    ];
                    let response = ui_kit::dropdown(ui, "pref_saved_model_compression", &mut selected, &options);
                    crate::scenario::publish_target("prefs:saved_model_compression", response.rect);
                    for (choice, option) in all.iter().zip(options) {
                        if let Some(rect) = crate::scenario::rect_of(&format!("dialog:{}:{option}", tr!(app, "prefs.saved_model_compression"))) {
                            crate::scenario::publish_target(&format!("dialog:list:{}", choice.label_id()), rect);
                        }
                    }
                    if let Some(choice) = all.get(selected).filter(|_| !locked) {
                        app.preferences.saved_model_compression = *choice;
                    }
                });
            });
        });
    });
}

/// The kernel the designs are built on (`Prefs::kernel`): solidcore, or another kernel this build
/// has (`solidcraft_kernel::held_kernel::offered`). Shown only in a build with more than one, so
/// the builds we ship show no row. Choosing one switches the kernel and rebuilds the open designs ([`super::apply_kernel`]).
fn kernel_section(app: &mut SolveApp, ui: &mut egui::Ui, labels: f32) {
    let offered = solidcraft_engine::kernel::held_kernel::offered();
    if offered.is_empty() {
        return;
    }
    let t = Tokens::get();
    ui_kit::settings_section(ui, "kernel", tr!(app, "prefs.kernel"), |ui| {
        ui_kit::settings_form(ui, labels, |ui| {
            ui_kit::row(ui, tr!(app, "prefs.kernel_build_on"), |ui| {
                ui_kit::settings_control_width(ui, t.space_24 * 11.0 + t.space_16, |ui| {
                    let chosen = super::kernel_shown(&app.preferences.kernel, &offered);
                    let choice = ui_kit::dropdown_menu(ui, "pref_kernel", chosen.unwrap_or(solidcraft_engine::kernel::api::route::SOLIDCORE), |ui| {
                        for name in std::iter::once(None).chain(offered.iter().copied().map(Some)) {
                            let label = name.unwrap_or(solidcraft_engine::kernel::api::route::SOLIDCORE);
                            let response = ui_kit::list_picker(ui, label, label, chosen == name);
                            crate::scenario::publish_rect(&format!("prefs:kernel_{label}"), response.rect);
                            if response.clicked() {
                                app.preferences.kernel = name.unwrap_or(solidcraft_engine::kernel::api::route::SOLIDCORE).to_owned();
                                ui.close();
                            }
                        }
                    });
                    crate::scenario::publish_rect("prefs:kernel", choice.rect);
                });
            });
            ui_kit::text(ui, tr!(app, "prefs.kernel_note"), ui_kit::Text::Note("kernel"));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::add_linked_file_folder;

    #[test]
    fn add_linked_file_folder_trims_and_ignores_duplicates() {
        let mut folders = Vec::new();
        assert!(!add_linked_file_folder(&mut folders, None));
        assert!(!add_linked_file_folder(&mut folders, Some("   ".into())));
        assert!(folders.is_empty());

        assert!(add_linked_file_folder(&mut folders, Some("  /work/parts  ".into())));
        assert!(!add_linked_file_folder(&mut folders, Some("/work/parts".into())));
        assert_eq!(folders, ["/work/parts"]);

        if cfg!(windows) {
            assert!(!add_linked_file_folder(&mut folders, Some("/WORK/PARTS".into())));
        }
        assert!(add_linked_file_folder(&mut folders, Some("/work/assemblies".into())));
        assert_eq!(folders, ["/work/parts", "/work/assemblies"]);
    }
}
