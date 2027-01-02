//! Pen & Touch preferences, laid out like the 3D mouse page: what the pen in use has shown it can
//! do, the settings for it, and the touchscreen's. Features are named generically (barrel button,
//! eraser), never by device.
use super::*;

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_page(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui_kit::settings_heading(ui, tr!(app, "prefs.structure.pen"), tr!(app, "prefs.structure.pen_note"));
        device(app, ui);
        if app.preferences.pen_wheel {
            ui_kit::settings_section(ui, "pen_wheel", tr!(app, "prefs.pen.right_click_wheel"), |ui| wheel(app, ui));
        }
        ui_kit::settings_form(ui, FORM_LABEL_WIDTH, |ui| touch(app, ui));
        ui_kit::settings_section(ui, "pen_buttons", tr!(app, "ui.3d_mouse_buttons"), |ui| buttons(app, ui));
        reports(app, ui);
    });
}

/// The pen's card: "Pen" with a badge for each feature it has reported since the app started, or
/// what to do to see them. Pencil mode, the pen's main switch, sits under it.
fn device(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    app.pen_detector.poll();
    if let Some(caps) = app.pen_detector.capabilities() {
        app.pointers.note_pen_descriptor(caps);
    }
    let caps = app.pointers.pen_caps();
    ui_kit::settings_section(ui, "pen_device", tr!(app, "prefs.navigation.device"), |ui| {
        let card = ui_kit::settings_card(ui, |ui| {
            // Native wrapping labels use the initial row height as their first-line minimum.
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), t.control_height),
                egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
                |ui| {
                    if caps.pen {
                        ui_kit::text(ui, tr!(app, "ui.pen"), ui_kit::Text::Inline);
                        let state = if app.pointers.pen_reading().is_some() { tr!(app, "ui.pen_in_use") } else { tr!(app, "ui.pen_detected") };
                        ui_kit::settings_state_badge(ui, state, ui_kit::SettingsBadgeTone::Success);
                        for (has, name) in [
                            (caps.eraser, "ui.pen_eraser"),
                            (caps.barrel, "ui.pen_barrel_button"),
                            (caps.side, "ui.pen_side_button"),
                            (caps.hover, "ui.pen_hover"),
                        ] {
                            if has {
                                ui_kit::settings_state_badge(ui, app.tr_by_id(name), ui_kit::SettingsBadgeTone::Neutral);
                            }
                        }
                        if let Some(descriptor) = app.pen_detector.capabilities() {
                            for (has, name) in [(descriptor.pressure, "ui.pen_report_pressure"), (descriptor.in_range, "ui.pen_proximity")] {
                                if has {
                                    ui_kit::settings_state_badge(ui, app.tr_by_id(name), ui_kit::SettingsBadgeTone::Neutral);
                                }
                            }
                        }
                    } else {
                        // The desktop reads pens only through the X11 reader (docs/input-sources.md): elsewhere
                        // the line says this build doesn't, and where it runs, that a pen may come as a finger.
                        let status = if cfg!(target_arch = "wasm32") {
                            tr!(app, "ui.pen_none")
                        } else if app.desktop_pen_reader {
                            tr!(app, "ui.pen_none_native")
                        } else {
                            tr!(app, "ui.pen_not_read_here")
                        };
                        let response = ui_kit::text(ui, status, ui_kit::Text::Report("pen_status", false));
                        crate::scenario::publish_target("prefs:pen_status", response.rect);
                    }
                },
            );
            if app.pen_detector.request.is_some() {
                ui_kit::settings_form(ui, 0.0, |ui| detection(app, ui));
            }
        });
        crate::scenario::publish_rect("prefs:pen_device_card", card.response.rect);
        if cfg!(target_arch = "wasm32") || caps.pen {
            ui_kit::text(ui, tr!(app, "ui.pen_discovery_hint"), ui_kit::Text::Hint("pen_discovery_hint"));
        }
        // On the desktop, once the platform has reported a pen: where a pen still arrives as a
        // finger (Windows), Pencil mode would take it for one (docs/input-sources.md). Once it is
        // on, it stays offered, so it can always be turned off.
        if cfg!(target_arch = "wasm32") || caps.pen || app.preferences.pencil_mode {
            super::sketch::check(ui, "pencil_mode", "prefs.pencil_mode", Some("prefs.pencil_navigation_tip"), &mut app.preferences.pencil_mode);
        }
        right_click(app, ui);
    });
}

/// What a pen's right-click in the view opens: the pen wheel or the menu a mouse gets.
fn right_click(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_form(ui, FORM_LABEL_WIDTH, |ui| {
        ui_kit::row(ui, tr!(app, "prefs.pen.right_click_opens"), |ui| {
            let mut selected = usize::from(!app.preferences.pen_wheel);
            let options = [tr!(app, "prefs.pen.right_click_wheel"), tr!(app, "prefs.pen.right_click_menu")];
            let response = ui_kit::segmented(ui, &mut selected, &options, Default::default());
            if response {
                app.preferences.pen_wheel = selected == 0;
            }
        });
    });
}

/// Seven clockwise overrides and a reserved More wedge, using the button jobs' command picker.
fn wheel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let (_, jobs) = button_job_entries(app, false);
    let mut entries = vec![("selection".to_string(), tr!(app, "prefs.pen.wheel_selection").to_string())];
    entries.extend(crate::pen_wheel::categories(&crate::context_menu::items(app, &crate::context_menu::Target::Viewport)).into_iter().map(|item| {
        (
            format!("category:{}", item.id),
            tr!(app, "prefs.pen.wheel_category", name = solidcraft_ui_text::tr_command(&item.id, &item.label)).to_string(),
        )
    }));
    entries.extend(jobs.into_iter().filter(|(value, _)| value.starts_with("cmd:")));
    let rings = setting::pen_wheel_categories(app, ui);
    crate::scenario::publish_target("prefs:pen_wheel_categories", rings.rect);
    ui_kit::settings_form(ui, FORM_LABEL_WIDTH, |ui| {
        hint_under_controls(ui, tr!(app, "prefs.pen.wheel_hint"), "pen_wheel_hint");
        for position in 0..crate::pen_wheel::EDITABLE_SLOTS {
            let name = tr!(app, "prefs.pen.wheel_slot", number = &(position + 1).to_string()).to_string();
            ui_kit::row(ui, &name, |ui| {
                ui.horizontal(|ui| {
                    let t = Tokens::get();
                    let width =
                        (ui.available_width() - 2.0 * (t.form_close_size - t.space_4) - 2.0 * ui.spacing().item_spacing.x).max(t.control_height);
                    let current = app.preferences.pen_wheel_slots.get(position).cloned().flatten();
                    let choice = ui
                        .allocate_ui_with_layout(egui::vec2(width, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            wheel_picker(ui, position, current.as_deref(), &entries)
                        })
                        .inner;
                    if let Some(choice) = choice
                        && let Some(slot) = app.preferences.pen_wheel_slots.get_mut(position)
                    {
                        *slot = choice;
                    }
                    for (glyph, label, side, target) in [
                        (ui_kit::MOVE_UP, tr!(app, "prefs.pen.wheel_up"), "up", position.checked_sub(1)),
                        (
                            ui_kit::MOVE_DOWN,
                            tr!(app, "prefs.pen.wheel_down"),
                            "down",
                            (position + 1 < crate::pen_wheel::EDITABLE_SLOTS).then_some(position + 1),
                        ),
                    ] {
                        let response = ui_kit::compact_button(ui, glyph, label, target.is_some(), false);
                        crate::scenario::publish_target(&format!("prefs:pen_wheel_{side}:{position}"), response.rect);
                        if response.clicked()
                            && let Some(target) = target
                        {
                            crate::pen_wheel::reorder(&mut app.preferences.pen_wheel_slots, position, target);
                        }
                    }
                });
            });
        }
        ui_kit::row(ui, "", |ui| {
            let reset = ui_kit::button(ui, tr!(app, "ui.reset"), ui_kit::Button::Normal);
            crate::scenario::publish_target("prefs:pen_wheel_reset", reset.rect);
            if reset.clicked() {
                app.preferences.pen_wheel_slots = Default::default();
            }
        });
    });
}

/// The same command entries, disambiguated labels and searchable widget as the 3D mouse picker.
fn wheel_picker(ui: &mut egui::Ui, position: usize, current: Option<&str>, entries: &[(String, String)]) -> Option<Option<String>> {
    let options: Vec<_> = entries.iter().map(|(value, label)| ui_kit::SearchOption { value, label, handle: Some(value) }).collect();
    let filter_id = egui::Id::unique(("sc_pen_wheel_filter", position));
    let mut filter: String = ui.data_mut(|data| data.get_temp(filter_id).unwrap_or_default());
    let value = current.map_or_else(|| "selection".to_string(), |id| if id.starts_with("category:") { id.to_string() } else { format!("cmd:{id}") });
    let shown = picked_label(entries, &value, || {
        if current.is_some_and(|id| id.starts_with("category:")) {
            crate::tr!("prefs.pen.wheel_category_missing").to_string()
        } else {
            current.unwrap_or_default().to_string()
        }
    });
    let id = format!("sc_pen_wheel_slot_{position}");
    let chosen = ui_kit::searchable_dropdown(ui, &id, &shown, &mut filter, &options, None, None);
    ui.data_mut(|data| data.insert_temp(filter_id, filter));
    chosen.map(|value| if value.starts_with("category:") { Some(value) } else { value.strip_prefix("cmd:").map(str::to_string) })
}

/// The platform supplies this only where descriptor detection is available.
fn detection(app: &mut SolveApp, ui: &mut egui::Ui) {
    use crate::pen_detection::Reply;
    if app.pen_detector.request.is_none() {
        return;
    }
    ui_kit::row(ui, "", |ui| {
        ui.add_enabled_ui(!app.pen_detector.pending(), |ui| {
            let response = ui_kit::button(ui, tr!(app, "ui.pen_detect"), ui_kit::Button::Normal);
            crate::scenario::publish_target("prefs:pen_detect", response.rect);
            if response.clicked() {
                app.pen_detector.start();
            }
            if app.pen_detector.tap_request.is_some() {
                let tap = ui_kit::button(ui, tr!(app, "ui.pen_tap_find"), ui_kit::Button::Normal);
                crate::scenario::publish_target("prefs:pen_tap_find", tap.rect);
                if tap.clicked() {
                    app.pen_detector.start_tap();
                }
            }
        });
    });
    let text = match app.pen_detector.reply.as_ref() {
        Some(Reply::Ready) => None,
        Some(Reply::PageFallback) => Some(tr!(app, "ui.pen_tap_page_fallback")),
        Some(Reply::TapWaiting) => Some(tr!(app, "ui.pen_tap_wait")),
        Some(Reply::Matched(_)) => Some(tr!(app, "ui.pen_tap_matched")),
        Some(Reply::Restored(_)) => Some(tr!(app, "ui.pen_tap_restored")),
        Some(Reply::Choices { refused: true, .. }) => Some(tr!(app, "ui.pen_tap_refused")),
        Some(Reply::Choices { .. }) => Some(tr!(app, "ui.pen_tap_unmatched")),
        Some(Reply::Found(_)) => Some(tr!(app, "ui.pen_detect_found")),
        Some(Reply::Cancelled) => Some(tr!(app, "ui.pen_detect_cancelled")),
        Some(Reply::Unavailable) => Some(tr!(app, "ui.pen_detect_unavailable")),
        None => None,
    };
    if let Some(text) = text {
        ui_kit::text(ui, text, ui_kit::Text::Hint("pen_detect_result"));
    }
    if let Some(Reply::Choices { candidates, .. }) = app.pen_detector.reply.as_ref() {
        let candidates = candidates.clone();
        for (index, caps) in candidates.into_iter().enumerate() {
            ui_kit::row(ui, "", |ui| {
                let label = app.tr_by_id(crate::pen_detection::label_key(caps));
                let response = ui_kit::button(ui, format!("{}. {label}", index + 1), ui_kit::Button::Normal);
                crate::scenario::publish_target(&format!("prefs:pen_tap_candidate:{index}"), response.rect);
                if response.clicked() {
                    app.pen_detector.choose(index);
                    ui.ctx().request_repaint();
                }
            });
        }
    }
}

/// Finger settings: moved here from Navigation with their stored keys and defaults unchanged.
fn touch(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_section(ui, "pen_touch", tr!(app, "prefs.pen.touch"), |ui| {
        let touch = setting::touchscreen_navigation(app, ui).backing_on_hover_text(tr!("nav.touchscreen.help"));
        crate::scenario::publish_target("prefs:touchscreen_navigation", touch.rect);
        let pad = setting::number_pad(app, ui);
        crate::scenario::publish_target("prefs:number_pad", pad.rect);
        let twist = setting::touch_twist_turns(app, ui);
        crate::scenario::publish_target("prefs:touch_twist_turns", twist.rect);
        if app.preferences.touch_twist_turns {
            ui_kit::row(ui, tr!(app, "prefs.touch_twist_snap"), |ui| {
                ui_kit::settings_search::note_choices(
                    ui,
                    &[
                        tr!(app, "prefs.touch_twist_snap_off"),
                        tr!(app, "prefs.touch_twist_snap_15"),
                        tr!(app, "prefs.touch_twist_snap_45"),
                        tr!(app, "prefs.touch_twist_snap_90"),
                    ],
                );
                let selected = app.tr_by_id(app.preferences.touch_twist_snap.label()).to_string();
                let response = ui_kit::settings_control_width(ui, Tokens::get().space_24 * 10.0, |ui| {
                    ui_kit::dropdown_menu(ui, "touch_twist_snap", &selected, |ui| {
                        for (key, choice) in [
                            ("off", TouchTwistSnap::Off),
                            ("15", TouchTwistSnap::Fifteen),
                            ("45", TouchTwistSnap::FortyFive),
                            ("90", TouchTwistSnap::Ninety),
                        ] {
                            let label = app.tr_by_id(choice.label());
                            let response = ui_kit::list_picker(ui, key, label, app.preferences.touch_twist_snap == choice);
                            crate::scenario::publish_target(&format!("prefs:touch_twist_snap:{key}"), response.rect);
                            if response.clicked() {
                                app.preferences.touch_twist_snap = choice;
                            }
                        }
                    })
                })
                .backing_on_hover_text(tr!(app, "prefs.touch_twist_snap_tip"));
                crate::scenario::publish_target("prefs:touch_twist_snap", response.rect);
                response
            });
        }
    });
}

/// What each pen button does: a row for each button the pen has shown it has, or that has a job
/// saved, with the same searchable list of jobs a 3D mouse button gets, plus the pen's own.
fn buttons(app: &mut SolveApp, ui: &mut egui::Ui) {
    use crate::pen_buttons::PenButton;
    let caps = app.pointers.pen_caps();
    let has = |button: PenButton| match button {
        PenButton::Barrel => caps.barrel,
        PenButton::Side => caps.side,
        PenButton::Eraser => caps.eraser,
        PenButton::Hold => caps.pen,
    };
    let shown: Vec<PenButton> = PenButton::ALL.into_iter().filter(|&b| has(b) || app.preferences.pen_buttons.contains_key(&b)).collect();
    ui_kit::settings_form(ui, FORM_LABEL_WIDTH, |ui| {
        let hint = if shown.is_empty() { tr!(app, "prefs.pen.buttons_empty") } else { tr!(app, "ui.pen_buttons_hint") };
        hint_under_controls(ui, hint, "pen_buttons");
    });
    if shown.is_empty() {
        return;
    }
    let columns =
        [ui_kit::Column::new(tr!("ui.3d_mouse_buttons"), 1.0).flex(), ui_kit::Column::new(solidcraft_ui_text::tr_label("Actions"), 2.0).flex()];
    let mut picked = Vec::new();
    let mut rows = Vec::new();
    ui_kit::table_fitted(ui, "pen_buttons", &columns, tr!(app, "ui.pen_buttons_hint"), |ui, table| {
        if !ui_kit::settings_search::suppress_chrome(ui) {
            table.headers(ui, |_, _| false);
        }
        for &button in &shown {
            let name = app.tr_by_id(button.label()).to_string();
            let current = crate::pen_buttons::job(app, button);
            ui_kit::settings_search::set_control(ui, &name);
            let response = table.row(ui, &name, false, |row| {
                row.cell(|ui| ui_kit::text(ui, &name, ui_kit::Text::Cell));
                if let Some(choice) = row.cell(|ui| ui_kit::named_control(ui, &name, |ui| pen_job_picker(app, ui, button, current.as_ref()))) {
                    picked.push((button, choice));
                }
            });
            rows.push((name, response.rect));
        }
    });
    for (name, rect) in rows {
        ui_kit::settings_search::remember(ui, &name, rect);
        crate::scenario::publish_target(&format!("dialog:row:{name}"), rect);
    }
    for (button, choice) in picked {
        match choice {
            Some(job) => app.preferences.pen_buttons.insert(button, job),
            None => app.preferences.pen_buttons.remove(&button),
        };
    }
    if !app.preferences.pen_buttons.is_empty() {
        ui_kit::settings_form(ui, FORM_LABEL_WIDTH, |ui| {
            ui_kit::row(ui, "", |ui| {
                if ui_kit::button(ui, tr!(app, "ui.3d_mouse_buttons_reset"), ui_kit::Button::Normal).clicked() {
                    app.preferences.pen_buttons.clear();
                }
            });
        });
    }
}

/// The jobs a pen button can have: as the system reports it (none), the pen's own, then the 3D
/// mouse's views, keys that need no holding, and every command.
fn pen_jobs() -> Vec<Option<crate::pen_buttons::PenJob>> {
    use crate::pen_buttons::PenJob;
    use crate::space_mouse::{ButtonJob, ButtonKey};
    let views = ["home", "fit", "top", "front", "right", "left", "back", "bottom", "iso"].map(|view| ButtonJob::View(view.into()));
    let keys = [ButtonKey::Esc, ButtonKey::Enter, ButtonKey::Delete, ButtonKey::Tab, ButtonKey::Space].map(ButtonJob::Key);
    let commands = solidcraft_engine::command_specs().into_iter().map(|spec| ButtonJob::Command(spec.id.into()));
    [None, Some(PenJob::RightClick), Some(PenJob::Orbit), Some(PenJob::Nothing)]
        .into_iter()
        .chain(views.into_iter().chain(keys).chain(commands).map(|job| Some(PenJob::Run(job))))
        .collect()
}

/// A pen job as the picker's value and label.
fn pen_job_entry(app: &SolveApp, job: Option<&crate::pen_buttons::PenJob>) -> (String, String) {
    use crate::pen_buttons::PenJob;
    match job {
        None => ("none".into(), tr!(app, "ui.pen_button_as_reported").to_string()),
        Some(PenJob::RightClick) => ("right_click".into(), tr!(app, "ui.pen_button_right_click").to_string()),
        Some(PenJob::Orbit) => ("orbit".into(), tr!(app, "ui.pen_button_orbit").to_string()),
        Some(PenJob::Nothing) => ("nothing".into(), tr!(app, "ui.3d_mouse_button_nothing").to_string()),
        Some(PenJob::Run(job)) => (button_job_value(Some(job)), button_job_label(app, false, Some(job))),
    }
}

/// A pen button's jobs in its picker's order, with each job's (value, label); without "as
/// reported" for a button that `has_default`.
fn pen_job_entries(app: &SolveApp, has_default: bool) -> (Vec<Option<crate::pen_buttons::PenJob>>, Vec<(String, String)>) {
    let jobs: Vec<_> = pen_jobs().into_iter().filter(|job| job.is_some() || !has_default).collect();
    let entries = distinct_job_labels(app, jobs.iter().map(|job| pen_job_entry(app, job.as_ref())).collect());
    (jobs, entries)
}

/// A pen button's job, picked in the kit's searchable dropdown. `Some` with the new job when one
/// is picked.
fn pen_job_picker(
    app: &SolveApp,
    ui: &mut egui::Ui,
    button: crate::pen_buttons::PenButton,
    current: Option<&crate::pen_buttons::PenJob>,
) -> Option<Option<crate::pen_buttons::PenJob>> {
    // A pen's only side button is a right-click until another job is set: "as reported" would be
    // the same choice under another name, so it isn't offered.
    let has_default = crate::pen_buttons::only_side_button(app.pointers.observed_pen_caps()) == Some(button);
    let (jobs, entries) = pen_job_entries(app, has_default);
    let options: Vec<_> = entries.iter().map(|(value, label)| ui_kit::SearchOption { value, label, handle: None }).collect();
    let filter_id = egui::Id::unique(("sc_pen_button_filter", button));
    let mut filter: String = ui.data_mut(|data| data.get_temp(filter_id).unwrap_or_default());
    let id = format!("sc_pen_button_{button:?}");
    let (current_value, fallback) = pen_job_entry(app, current);
    let shown = picked_label(&entries, &current_value, || fallback);
    let chosen = ui_kit::searchable_dropdown(ui, &id, &shown, &mut filter, &options, None, None);
    ui.data_mut(|data| data.insert_temp(filter_id, filter));
    let chosen = chosen?;
    jobs.into_iter().zip(entries).find_map(|(job, (value, _))| (value == chosen).then_some(job))
}

/// What the pen and the fingers report, as the app reads them (a platform's own button numbering
/// may already be renamed by its reader): a diagnostic for testers, with no interpretation beyond
/// naming the source and splitting the button bits.
fn reports(app: &mut SolveApp, ui: &mut egui::Ui) {
    use crate::input_sources::{Phase, Source};
    let reading = app.pointers.pen_reading();
    let none = solidcraft_ui_text::tr_label("None").to_string();
    let source = |s: Source| match s {
        Source::Pen => tr!(app, "ui.pen").to_string(),
        Source::Eraser => tr!(app, "ui.pen_eraser").to_string(),
        Source::Mouse => tr!(app, "ui.pen_report_mouse").to_string(),
        Source::Touch => tr!(app, "prefs.pen.touch").to_string(),
        Source::Unknown => tr!(app, "ui.pen_report_unknown").to_string(),
    };
    let pointer = app.pointers.latest().map_or_else(|| none.clone(), |(s, _)| source(s));
    let buttons = reading.map_or_else(|| none.clone(), |r| button_bits(r.buttons));
    let pressure = reading.and_then(|r| r.sample.pressure).map_or_else(
        || none.clone(),
        |p| if (p - 0.5).abs() < f32::EPSILON { format!("{p:.2}, {}", tr!(app, "ui.pen_report_maybe_default")) } else { format!("{p:.2}") },
    );
    let tilt = reading.map(|r| r.sample.tilt).and_then(|t| match (t.x, t.y, t.altitude, t.azimuth) {
        (Some(x), Some(y), _, _) => Some(format!("x {x:.0}°, y {y:.0}°")),
        (_, _, Some(alt), Some(az)) => Some(format!("{:.0}° / {:.0}°", alt.to_degrees(), az.to_degrees())),
        _ => None,
    });
    let twist = reading.and_then(|r| r.sample.twist).map(|t| format!("{t:.0}°"));
    let contact = reading.map_or_else(
        || none.clone(),
        |r| match r.phase {
            Phase::Leave | Phase::Cancel => tr!(app, "ui.pen_report_away").to_string(),
            _ if r.touching() => tr!(app, "ui.pen_report_touching").to_string(),
            _ => tr!(app, "ui.pen_report_hovering").to_string(),
        },
    );
    let fingers = app.pointers.fingers_down().to_string();
    let rows = [
        (tr!(app, "ui.3d_mouse_buttons"), buttons),
        (tr!(app, "ui.pen_report_pressure"), pressure),
        (tr!(app, "ui.pen_report_tilt"), tilt.unwrap_or_else(|| none.clone())),
        (tr!(app, "ui.twist"), twist.unwrap_or_else(|| none.clone())),
        (tr!(app, "ui.pen_report_contact"), contact),
    ];
    ui_kit::settings_section(ui, "pen_reports", tr!(app, "prefs.pen.input_readings"), |ui| {
        ui_kit::settings_form(ui, FORM_LABEL_WIDTH, |ui| {
            hint_under_controls(ui, tr!(app, "prefs.pen.reports_hint"), "pen_reports");
            ui_kit::row(ui, tr!(app, "ui.pen_report_pointer"), |ui| {
                ui_kit::text(ui, &pointer, ui_kit::Text::Inline);
            });
            ui_kit::row(ui, tr!(app, "ui.pen_report_fingers"), |ui| {
                ui_kit::text(ui, &fingers, ui_kit::Text::Inline);
            });
            ui_kit::text(ui, tr!(app, "ui.pen_report_last_sample"), ui_kit::Text::Heading("pen_last_sample"));
            for (label, value) in &rows {
                ui_kit::row(ui, label, |ui| {
                    ui_kit::text(ui, value, ui_kit::Text::Inline);
                });
            }
        });
    });
}

/// The platform's button bits as a number and the bits it is made of: `5 = 1 + 4`.
fn button_bits(buttons: u16) -> String {
    let bits: Vec<String> = (0..16).map(|i| 1u16 << i).filter(|b| buttons & b != 0).map(|b| b.to_string()).collect();
    if bits.len() > 1 { format!("{buttons} = {}", bits.join(" + ")) } else { buttons.to_string() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pen_page_reset_restores_selection_slots() {
        let mut prefs = super::Prefs::default();
        prefs.pen_wheel_slots[2] = Some("edit.undo".into());
        super::super::reset_preferences(&mut prefs, super::PAGE_PEN);
        assert!(prefs.pen_wheel_slots.iter().all(Option::is_none));
    }

    /// The pen buttons' picker tells the sketch and the solid Fillet apart, as the 3D mouse's does
    /// (#25978).
    #[test]
    fn the_pen_job_picker_tells_commands_with_the_same_label_apart() {
        let app = crate::SolveApp::new(Default::default(), Default::default());
        let (_, entries) = super::pen_job_entries(&app, false);
        let label = |value: &str| entries.iter().find(|(v, _)| v == value).map(|(_, label)| label.as_str());
        assert_eq!(label("cmd:sketch.fillet"), Some("Fillet (SKETCH › MODIFY)"));
        assert_eq!(label("cmd:solid.fillet"), Some("Fillet (MODEL › MODIFY)"));
    }

    #[test]
    fn mouse_pointer_leaves_readings_under_last_pen_sample() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        let mut pen = PointerEvent::new(Source::Pen, 3, Phase::Down, egui::pos2(10.0, 10.0), 0.0);
        pen.buttons = 3;
        pen.sample.pressure = Some(0.75);
        let mut frame = PointerFrame::default();
        frame.push(pen);
        app.pointers.begin_frame(frame, &[]);
        let mut frame = PointerFrame::default();
        frame.push(PointerEvent::new(Source::Mouse, 1, Phase::Move, egui::pos2(20.0, 20.0), 1.0));
        app.pointers.begin_frame(frame, &[]);

        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(Default::default(), |ui| super::reports(&mut app, ui));
        output.textures_delta.clear();
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        let index = |text: &str| texts.iter().position(|drawn| drawn == text).unwrap_or_else(|| panic!("{text:?} missing from {texts:?}"));
        assert!(index("Last pointer") < index("Mouse"));
        assert!(index("Mouse") < index("Last pen sample"));
        assert!(index("Fingers down") < index("Last pen sample"));
        for text in ["Buttons", "3 = 1 + 2", "Pressure", "0.75", "Contact", "Touching"] {
            assert!(index("Last pen sample") < index(text), "{text} belongs to the retained pen sample");
        }
    }

    #[test]
    fn hovering_eraser_is_shown_without_claiming_tip_contact() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        let mut event = PointerEvent::new(Source::Eraser, 3, Phase::Down, egui::pos2(10.0, 10.0), 0.0);
        event.buttons = 32;
        event.sample.pressure = Some(0.0);
        let mut frame = PointerFrame::default();
        frame.push(event);
        app.pointers.begin_frame(frame, &[]);
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            super::device(&mut app, ui);
            super::reports(&mut app, ui);
        });
        output.textures_delta.clear();
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        for text in ["Hover", "32", "0.00", "Hovering"] {
            assert!(texts.iter().any(|t| t == text), "{text} missing from {texts:?}");
        }
        assert!(!texts.iter().any(|t| t == "Touching"));
    }

    #[test]
    fn descriptor_prefills_card_without_a_pointer_sample_or_fake_hover() {
        use crate::pen_detection::{Capabilities, Reply};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.pen_detector.request = Some(Box::new(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Reply::Found(Capabilities {
                barrel: true,
                secondary_barrel: true,
                invert: true,
                in_range: true,
                pressure: true,
                ..Default::default()
            }))
            .unwrap();
            rx
        }));
        assert_eq!(app.pen_detector.reply, None, "nothing requested on startup");
        app.pen_detector.start();
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(Default::default(), |ui| super::device(&mut app, ui));
        output.textures_delta.clear();
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        for text in ["Detected", "Barrel button", "Side button", "Pressure", "Proximity reporting"] {
            assert!(texts.iter().any(|t| t == text), "{text} missing from {texts:?}");
        }
        let caps = app.pointers.pen_caps();
        assert!(caps.pen && caps.barrel && caps.side && caps.eraser);
        assert!(!caps.hover, "in-range support is not proof of hover");
        assert_eq!(app.pointers.pen_reading(), None);
        assert!(!crate::pen_offer::offerable(&app), "descriptor discovery does not count as the first pen input");
        assert!(!app.pen_detector.pending());
    }

    #[test]
    fn tap_discovery_keeps_waiting_then_offers_descriptor_choices() {
        use crate::pen_detection::{Capabilities, Reply};
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.pen_detector.request = Some(Box::new(|| std::sync::mpsc::channel().1));
        let (tx, rx) = std::sync::mpsc::channel();
        let rx = std::cell::RefCell::new(Some(rx));
        app.pen_detector.tap_request = Some(Box::new(move || rx.borrow_mut().take().unwrap()));
        let caps = Capabilities { barrel: true, secondary_barrel: true, eraser: true, ..Default::default() };
        app.pen_detector.choose = Some(Box::new(move |index| (index == 0).then_some(caps)));
        app.pen_detector.start_tap();
        tx.send(Reply::TapWaiting).unwrap();
        app.pen_detector.poll();
        assert!(app.pen_detector.pending());
        assert_eq!(app.pen_detector.reply, Some(Reply::TapWaiting));
        // Both updates may arrive before one frame is drawn.
        tx.send(Reply::TapWaiting).unwrap();
        tx.send(Reply::Choices { candidates: vec![caps], refused: true }).unwrap();
        app.pen_detector.poll();
        assert!(!app.pen_detector.pending());
        let ctx = crate::fonts::test_context();
        let mut output = ctx.run_ui(Default::default(), |ui| super::detection(&mut app, ui));
        output.textures_delta.clear();
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t == "Tap to find my pen"), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("Pen with 2 side buttons and an eraser")), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("blocked pen reports")), "{texts:?}");
        app.pen_detector.choose(0);
        assert_eq!(app.pen_detector.reply, Some(Reply::Found(caps)));
        assert_eq!(app.pointers.pen_reading(), None);
    }

    #[test]
    fn button_bits_name_each_bit() {
        assert_eq!(super::button_bits(0), "0");
        assert_eq!(super::button_bits(4), "4");
        assert_eq!(super::button_bits(5), "5 = 1 + 4");
        assert_eq!(super::button_bits(33), "33 = 1 + 32");
    }
}
