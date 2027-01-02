//! Modelling-tool preferences composed from shared controls and canonical figures.
use super::*;

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui_kit::settings_page(ui, |ui| {
        ui_kit::settings_heading(ui, tr!(app, "prefs.structure.tools"), tr!(app, "prefs.structure.tools_note"));
        ui_kit::settings_section(ui, "create", tr!(app, "ui.create"), |ui| {
            create_card(ui, |ui| {
                create_row(ui, tr!(app, "ui.hole"), None, &["hole"], true, |ui| {
                    for (setting, help, key, legacy) in [
                        (
                            setting::hole_snaps as fn(&mut SolveApp, &mut egui::Ui) -> egui::Response,
                            "prefs.design_tools.hole_snaps_help",
                            "hole_snaps",
                            "Snap to face and edge centres",
                        ),
                        (setting::hole_moves, "prefs.design_tools.hole_moves_help", "hole_moves", "Move holes by clicking or dragging"),
                        (setting::hole_several, "prefs.design_tools.hole_several_help", "hole_several", "Several holes on one face"),
                        (setting::hole_group, "prefs.design_tools.hole_group_help", "hole_group", "Group holes made together"),
                    ] {
                        ui_kit::settings_search::wrapped_row(ui, |ui| {
                            let response = setting(app, ui).backing_on_hover_text(app.tr_by_id(help));
                            crate::scenario::publish_target(&format!("prefs:{key}"), response.rect);
                            crate::scenario::publish_target(&format!("dialog:{legacy}"), response.rect);
                            if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                                ui_kit::help_icon(ui, app.tr_by_id(help));
                            }
                        });
                    }
                });
                create_row(ui, app.tr_label("Extrude"), None, &["extrude"], false, |ui| {
                    for (setting, help, key) in [
                        (
                            setting::extrude_auto_to_object as fn(&mut SolveApp, &mut egui::Ui) -> egui::Response,
                            "ui.extrude_auto_to_object_tip",
                            "extrude_auto_to_object",
                        ),
                        (setting::auto_operation, "prefs.auto_operation_note", "auto_operation"),
                        (setting::new_body_default, "prefs.new_body_default_note", "new_body_default"),
                        (setting::extrude_arrow_face_stops, "prefs.extrude_arrow_face_stops_note", "extrude_arrow_face_stops"),
                    ] {
                        ui_kit::settings_search::wrapped_row(ui, |ui| {
                            let response = setting(app, ui).backing_on_hover_text(app.tr_by_id(help));
                            crate::scenario::publish_target(&format!("prefs:{key}"), response.rect);
                            if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                                ui_kit::help_icon(ui, app.tr_by_id(help));
                            }
                        });
                    }
                    // Retain the newer controls and their original dependency after automatic operation.
                    let response = setting::extrude_view_isometric(app, ui);
                    crate::scenario::publish_target("prefs:extrude_view_isometric", response.rect);
                    let isometric = app.preferences.extrude_view_isometric;
                    ui_kit::settings_search::enabled_group(ui, isometric, |ui| {
                        let response = setting::extrude_view_return(app, ui);
                        crate::scenario::publish_target("prefs:extrude_view_return", response.rect);
                    });
                    extrude_start(app, ui);
                });
                // Found by the name of every feature that has the marker, as well as by the label.
                let placed = PLACED_FEATURES.iter().map(|key| app.tr_by_id(key)).collect::<Vec<_>>().join(" ");
                create_row(ui, tr!(app, "prefs.design_tools.placement_group"), Some(&placed), &["rest", "boss", "snap_fit"], false, |ui| {
                    ui_kit::settings_search::wrapped_row(ui, |ui| {
                        let response = setting::placement_handles(app, ui).backing_on_hover_text(tr!(app, "ui.placement_handles_tip"));
                        crate::scenario::publish_target("prefs:placement_handles", response.rect);
                        if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                            ui_kit::help_icon(ui, tr!(app, "ui.placement_handles_tip"));
                        }
                    });
                    ui_kit::settings_search::wrapped_row(ui, |ui| {
                        let response = setting::snap_points(app, ui);
                        crate::scenario::publish_target("prefs:snap_points", response.rect);
                    });
                });
            });
        });
        ui_kit::settings_section(ui, "command_dialog_values", tr!(app, "prefs.command_dialog_values"), |ui| {
            setting::remember_dialog_values(app, ui);
            setting::fillet_legacy_radius(app, ui);
        });
        ui_kit::settings_section(ui, "joint_move", tr!(app, "joint_move.settings"), |ui| {
            tool_group(ui, "", ui_kit::paint_assembly_move, |ui| {
                let response = setting::drive_joints_ghost(app, ui);
                crate::scenario::publish_target("prefs:drive_joints_ghost", response.rect);
                ui_kit::settings_search::wrapped_row(ui, |ui| {
                    let tip = tr!(app, "prefs.move_drag_highlights_tip");
                    let response = setting::move_drag_highlights(app, ui).backing_on_hover_text(tip);
                    crate::scenario::publish_target("prefs:move_drag_highlights", response.rect);
                    if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                        ui_kit::help_icon(ui, tip);
                    }
                });
                let label_width = ["joint_move.coarse", "joint_move.fine"]
                    .into_iter()
                    .map(|id| ui_kit::ContentWidth::label(ui, app.tr_by_id(id)))
                    .fold(0.0, f32::max)
                    + t.space_16
                    + t.space_4;
                ui_kit::settings_form(ui, label_width, |ui| {
                    ui_kit::settings_row_help(ui, tr!(app, "joint_move.coarse"), tr!(app, "joint_move.precision"), |ui| {
                        let response = ui_kit::named_control(ui, tr!(app, "prefs.design_tools.degrees"), |ui| {
                            ui_kit::settings_number(ui, &mut app.preferences.joint_rotation_coarse, 0.001..=180.0, 0.1)
                        });
                        crate::scenario::publish_target("prefs:joint_rotation_coarse", response.rect);
                        crate::scenario::publish_target("dialog:Near-axis rotation step (°)", response.rect);
                        ui_kit::text(ui, "deg", ui_kit::Text::Inline);
                    });
                    ui_kit::row(ui, tr!(app, "joint_move.fine"), |ui| {
                        let response = ui_kit::named_control(ui, tr!(app, "prefs.design_tools.degrees"), |ui| {
                            ui_kit::settings_number(ui, &mut app.preferences.joint_rotation_fine, 0.001..=180.0, 0.01)
                        });
                        crate::scenario::publish_target("prefs:joint_rotation_fine", response.rect);
                        crate::scenario::publish_target("dialog:Far-axis rotation step (°)", response.rect);
                        ui_kit::text(ui, "deg", ui_kit::Text::Inline);
                    });
                });
            });
        });
        ui_kit::settings_section(ui, "measure_pointer", tr!(app, "prefs.structure.measure_pointer"), |ui| {
            let width = ((ui.available_width() - t.space_10 * 2.0) / 3.0).max(t.space_24 * 8.0 + t.space_16).min(ui.available_width());
            let tiles: [(_, _, _, fn(&egui::Painter, egui::Rect)); 3] = [
                (
                    "measure_axis_distances",
                    tr!(app, "settings.measure_axis_distances"),
                    app.preferences.measure_axis_distances,
                    ui_kit::paint_measure_axis_distances,
                ),
                ("tool_cursor", app.tr_label("Show tool at cursor"), app.ui.tool_cursor, ui_kit::paint_tool_cursor),
                ("direct_interaction", tr!(app, "ui.direct_interaction"), app.preferences.direct_interaction, ui_kit::paint_direct_interaction),
            ];
            ui_kit::settings_search::wrapped_row(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(t.space_10, t.space_10);
                for (key, label, selected, figure) in tiles {
                    let response = ui_kit::toggle_tile(
                        ui,
                        &ui_kit::Card {
                            label,
                            sub: None,
                            selected,
                            enabled: true,
                            options: None,
                            check: false,
                            aspect: 120.0 / 64.0,
                            figure: &figure,
                        },
                        width,
                    );
                    crate::scenario::publish_target(&format!("prefs:{key}"), response.rect);
                    crate::scenario::publish_target(&format!("dialog:{label}"), response.rect);
                    match key {
                        "tool_cursor" => {
                            crate::scenario::publish_target("view:tool_cursor", response.rect);
                            crate::scenario::publish_target("dialog:Show tool at cursor", response.rect);
                        }
                        "measure_axis_distances" => crate::scenario::publish_target("dialog:Show X/Y/Z distances", response.rect),
                        _ => {}
                    }
                    if response.clicked() {
                        match key {
                            "measure_axis_distances" => app.preferences.measure_axis_distances = !selected,
                            "tool_cursor" => app.ui.tool_cursor = !selected,
                            _ => app.preferences.direct_interaction = !selected,
                        }
                    }
                    if key == "direct_interaction" {
                        response.backing_on_hover_text(app.tr_label("Work on the model directly in the viewport. Press a flat face or a profile and pull: up extrudes, down into a body cuts, and sideways movement sets the step size"));
                    }
                }
            });
            // The label and the help icon beside it.
            let label_width = ui_kit::ContentWidth::label(ui, tr!(app, "prefs.drag_arrow_size")) + t.space_16 + t.space_4;
            ui_kit::settings_form(ui, label_width, |ui| {
                drag_arrow_size(app, ui);
            });
        });
    });
}

/// How large the arrows that drag a value in the view are, shown and typed in percent (#38924).
fn drag_arrow_size(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_row_help(ui, tr!(app, "prefs.drag_arrow_size"), tr!(app, "prefs.drag_arrow_size_note"), |ui| {
        let scales = crate::canvas::ARROW_SCALES;
        let mut percent = app.preferences.drag_arrow_scale * 100.0;
        let options = ui_kit::Slider { step: Some(25.0), format: |v| format!("{v:.0}%"), ..Default::default() };
        let response = ui_kit::slider(ui, &mut percent, scales.start() * 100.0..=scales.end() * 100.0, options);
        if response.changed() {
            app.preferences.drag_arrow_scale = (percent / 100.0).clamp(*scales.start(), *scales.end());
        }
        crate::scenario::publish_rect("prefs:drag_arrow_size", response.rect);
    });
}

/// A single original figure beside a tool's complete setting stack. The columns wrap together
/// with their translated labels; search uses the same block gate as other compound preferences.
fn tool_group(ui: &mut egui::Ui, label: &str, figure: fn(&egui::Painter, egui::Rect), add: impl FnOnce(&mut egui::Ui)) {
    let gate = crate::ui_kit::settings_search::block_gate(ui, label, None);
    let before = crate::ui_kit::settings_search::hits(ui);
    if gate.as_ref().is_some_and(|gate| !gate.show) {
        crate::ui_kit::settings_search::run_hidden(ui, label, add);
        if let Some(gate) = &gate {
            crate::ui_kit::settings_search::block_finish(ui, gate, false, before);
        }
        return;
    }
    let t = Tokens::get();
    let figure_width = t.space_24 * 5.0;
    let available = ui.available_width();
    let controls_width = if available >= figure_width + t.space_14 + t.space_24 * 10.0 { available - figure_width - t.space_14 } else { available };
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
        ui.spacing_mut().item_spacing.x = t.space_14;
        ui.allocate_ui_with_layout(egui::vec2(figure_width.min(available), 0.0), egui::Layout::top_down(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.y = t.space_6;
            // The checkbox rows start with a little air; start the figure level with the first box.
            ui.add_space(t.space_6 - 1.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(figure_width.min(available), t.space_24 * 2.0 + t.space_16), egui::Sense::hover());
            figure(&ui.painter_at(rect), rect);
            if !label.is_empty() {
                ui_kit::text(ui, label, ui_kit::Text::Inline);
            }
        });
        ui.allocate_ui_with_layout(egui::vec2(controls_width, 0.0), egui::Layout::top_down(egui::Align::Min), add);
    });
    if let Some(gate) = &gate {
        crate::ui_kit::settings_search::block_finish(ui, gate, true, before);
    }
}

/// The Create section's card: one border around a row per tool.
fn create_card(ui: &mut egui::Ui, rows: impl FnOnce(&mut egui::Ui)) {
    let t = Tokens::get();
    if crate::ui_kit::settings_search::suppress_chrome(ui) {
        rows(ui);
        return;
    }
    ui_kit::Container::show_backing(
        ui,
        egui::Frame::NONE.fill(t.control_fill).stroke(egui::Stroke::new(1.0, t.dialog_border)).corner_radius(f32::from(t.radius_lg) + t.space_2),
        |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(ui.available_width());
            rows(ui);
        },
    );
}

/// One tool in the Create card: its icons in tiles and its name on the left, its settings on the
/// right, a rule above every row but the first. Search uses the same block gate as `tool_group`.
/// The features with a placement marker, by their name keys: Preferences search finds the
/// Placed features row by any of them.
const PLACED_FEATURES: &[&str] = &[
    "cmd.plastic_rest",
    "cmd.plastic_boss",
    "cmd.plastic_snap_fit",
    "ui.box",
    "ui.cylinder",
    "ui.cone",
    "ui.sphere",
    "ui.torus",
    "ui.coil",
    "cmd.solid_emboss",
];

/// A tool's row; `hint` is more text the search finds the row by (it is not shown).
fn create_row(ui: &mut egui::Ui, label: &str, hint: Option<&str>, icons: &[&str], first: bool, add: impl FnOnce(&mut egui::Ui)) {
    let gate = crate::ui_kit::settings_search::block_gate(ui, label, hint);
    let before = crate::ui_kit::settings_search::hits(ui);
    if gate.as_ref().is_some_and(|gate| !gate.show) {
        crate::ui_kit::settings_search::run_hidden(ui, label, add);
        if let Some(gate) = &gate {
            crate::ui_kit::settings_search::block_finish(ui, gate, false, before);
        }
        return;
    }
    let t = Tokens::get();
    let chrome = !crate::ui_kit::settings_search::suppress_chrome(ui);
    let margin = egui::Margin::symmetric(t.space_14 as i8, t.space_10 as i8);
    let row = egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let available = ui.available_width();
        let left = (available * 0.45).clamp(t.space_24 * 5.0, t.space_24 * 12.0 + t.space_4);
        let right = if available >= left + t.space_16 + t.space_24 * 8.0 { available - left - t.space_16 } else { available };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_16;
            ui.allocate_ui_with_layout(
                egui::vec2(left.min(available), t.space_24 + t.space_12),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(left.min(available));
                    ui.spacing_mut().item_spacing.x = t.space_6;
                    let tile = t.space_24 + t.space_12;
                    for icon in icons {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(tile, tile), egui::Sense::hover());
                        ui.painter().rect_filled(rect, t.radius_lg, t.pref_well);
                        crate::icons::paint_icon(ui.painter(), rect.shrink(t.space_4), icon, 1.0);
                    }
                    ui.add_space(t.space_4);
                    if !label.is_empty() {
                        ui.label(egui::RichText::new(label).font(crate::ui_kit::type_face::semibold(t.font_label)).color(t.form_ink));
                    }
                },
            );
            ui.allocate_ui_with_layout(egui::vec2(right, 0.0), egui::Layout::top_down(egui::Align::Min), add);
        });
    });
    if chrome && !first {
        // Not the first row: draw the rule at the row's top edge.
        ui.painter().hline(row.response.rect.x_range(), row.response.rect.top(), egui::Stroke::new(1.0, t.dialog_rule));
    }
    if let Some(gate) = &gate {
        crate::ui_kit::settings_search::block_finish(ui, gate, true, before);
    }
}

/// Where a new Extrude starts its distance (`extrude_start`), with the length for Custom beside it.
fn extrude_start(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let help = tr!(app, "prefs.extrude_start_note");
    ui_kit::settings_search::wrapped_row(ui, |ui| {
        ui_kit::text(ui, tr!(app, "prefs.extrude_start"), ui_kit::Text::Inline);
        if !crate::ui_kit::settings_search::suppress_chrome(ui) {
            ui_kit::help_icon(ui, help);
        }
    });
    ui_kit::settings_search::fold_empty(ui, |ui| {
        ui.horizontal(|ui| {
            let before = ui_kit::settings_search::hits(ui);
            ui_kit::settings_control_width(ui, t.space_24 * 6.0, |ui| {
                let mut selected = ExtrudeStart::ALL.iter().position(|v| *v == app.preferences.extrude_start).unwrap_or(0);
                let options = ExtrudeStart::ALL.map(|choice| app.tr_by_id(choice.label_id()));
                let response = ui_kit::dropdown(ui, "pref_extrude_start", &mut selected, &options).backing_on_hover_text(help);
                crate::scenario::publish_target("prefs:extrude_start", response.rect);
                if let Some(choice) = ExtrudeStart::ALL.get(selected) {
                    app.preferences.extrude_start = *choice;
                }
            });
            // The length has no words of its own to search for: it shows with the choice it belongs to.
            if ui_kit::settings_search::suppress_chrome(ui) && ui_kit::settings_search::hits(ui) == before {
                return;
            }
            ui.add_enabled_ui(app.preferences.extrude_start == ExtrudeStart::Custom, |ui| {
                ui_kit::settings_control_width(ui, t.space_24 * 5.0, |ui| {
                    let (_, response) = ui_kit::text_field_reserving(ui, &mut app.preferences.extrude_custom_distance, "10 mm", 0.0);
                    crate::scenario::publish_target("prefs:extrude_custom_distance", response.rect);
                });
            });
        });
    });
}
