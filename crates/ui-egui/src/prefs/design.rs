//! New-design defaults, with inline precision specimens.
use super::*;
use solidcraft_engine::doc::{display_units, expr};
use solidcraft_ui_kit::BackingTooltipExt as _;

fn arrow_setting(app: &mut SolveApp, ui: &mut egui::Ui) -> egui::Response {
    let wheel = app.preferences.wheel_steps_values();
    let response = setting::step_values(app, ui);
    if response.changed() {
        // Keep the inherited wheel choice when the buttons change for the first time.
        app.preferences.step_values_wheel = Some(wheel);
    }
    response
}

fn wheel_setting(app: &mut SolveApp, ui: &mut egui::Ui) -> egui::Response {
    let mut wheel = app.preferences.wheel_steps_values();
    let response = ui_kit::checkbox(ui, tr!(app, "prefs.step_wheel"), &mut wheel);
    if response.changed() {
        app.preferences.step_values_wheel = Some(wheel);
    }
    response
}

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let label_width = [
        "ui.units_of_new_designs",
        "ui.length_decimals",
        "ui.angle_decimals",
        "ui.mass_unit",
        "ui.mass_decimals",
        "prefs.parameter_list_rows",
        "prefs.grid_match_design_unit",
        "prefs.grid_step",
        "prefs.grid_unit",
        "prefs.origin_plane_names",
        "prefs.origin_plane_size",
        "prefs.stand_up_unknown",
        "prefs.export_name",
        "prefs.slicer_file_name",
        "prefs.designs_folder",
        "prefs.exports_folder",
        "prefs.insert_design_folder",
        "prefs.insert_step_folder",
        "prefs.insert_mesh_folder",
    ]
    .into_iter()
    .map(|id| ui_kit::ContentWidth::label(ui, app.tr_by_id(id)))
    .fold(0.0, f32::max)
        + t.space_16
        + t.space_4;
    ui_kit::settings_page(ui, |ui| {
        ui_kit::settings_heading(ui, tr!(app, "prefs.design"), tr!(app, "prefs.design_note"));
        ui_kit::settings_section(ui, "units", tr!(app, "prefs.units_precision"), |ui| {
            ui_kit::settings_form(ui, label_width, |ui| {
                let locked = app.policy.locks("default_units");
                ui_kit::row(ui, tr!(app, "ui.units_of_new_designs"), |ui| {
                    let mut selected = UNITS.iter().position(|u| *u == app.preferences.default_units).unwrap_or(0);
                    crate::policy::row(ui, locked, |ui| {
                        ui_kit::segmented(
                            ui,
                            &mut selected,
                            UNITS,
                            ui_kit::Segments {
                                intrinsic: true,
                                targets: &[
                                    "prefs:default_units:mm",
                                    "prefs:default_units:cm",
                                    "prefs:default_units:m",
                                    "prefs:default_units:in",
                                    "prefs:default_units:ft",
                                ],
                                ..Default::default()
                            },
                        )
                    });
                    if let Some(unit) = UNITS.get(selected)
                        && app.preferences.default_units != *unit
                    {
                        app.preferences.default_units = (*unit).into();
                        default_units_changed(app);
                    }
                });
                ui_kit::row(ui, tr!(app, "ui.length_decimals"), |ui| {
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.x = t.space_24 * 2.0 + t.space_8;
                        let response = ui_kit::whole_number_field(ui, &mut app.preferences.length_decimals, 0..=6, "");
                        crate::scenario::publish_target("prefs:length_decimals", response.rect);
                    });
                    ui.add_space(t.space_6);
                    let sample = length_decimals_sample(&app.preferences.default_units, app.preferences.length_decimals);
                    ui_kit::settings_precision_sample(ui, &sample);
                });
                ui_kit::row(ui, tr!(app, "ui.angle_decimals"), |ui| {
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.x = t.space_24 * 2.0 + t.space_8;
                        let response = ui_kit::whole_number_field(ui, &mut app.preferences.angle_decimals, 0..=6, "");
                        crate::scenario::publish_target("prefs:angle_decimals", response.rect);
                    });
                    ui.add_space(t.space_6);
                    ui_kit::settings_precision_sample(ui, &format!("{:.*}°", usize::from(app.preferences.angle_decimals.min(6)), 45.0));
                });
                ui_kit::row(ui, tr!(app, "ui.mass_unit"), |ui| {
                    let units = mass_units();
                    // Another saved unit shows as kilograms, as `show_mass` reads it.
                    let default = units.iter().position(|u| *u == expr::Kind::Mass.default_unit()).unwrap_or(0);
                    let mut selected = units.iter().position(|u| *u == app.preferences.mass_unit).unwrap_or(default);
                    ui_kit::segmented(ui, &mut selected, &units, ui_kit::Segments { intrinsic: true, ..Default::default() });
                    if let Some(unit) = units.get(selected)
                        && app.preferences.mass_unit != *unit
                    {
                        app.preferences.mass_unit = (*unit).into();
                    }
                });
                ui_kit::row(ui, tr!(app, "ui.mass_decimals"), |ui| {
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.x = t.space_24 * 2.0 + t.space_8;
                        // Up to what `ui.prefs` accepts, so drawing the page never changes a saved value.
                        let response = ui_kit::whole_number_field(ui, &mut app.preferences.mass_decimals, 0..=display_units::MAX_DECIMALS, "");
                        crate::scenario::publish_target("prefs:mass_decimals", response.rect);
                    });
                    ui.add_space(t.space_6);
                    ui_kit::settings_precision_sample(ui, &show_mass(app, 9420.0));
                });
                ui_kit::settings_row_help(ui, tr!(app, "prefs.parameter_list_rows"), tr!(app, "prefs.parameter_list_rows_tip"), |ui| {
                    let response = ui_kit::named_control(ui, tr!(app, "prefs.design_tools.rows"), |ui| {
                        ui_kit::settings_whole_number(ui, &mut app.preferences.parameter_list_rows, PARAMETER_LIST_ROWS)
                    });
                    crate::scenario::publish_target("prefs:parameter_list_rows", response.rect);
                    crate::scenario::publish_target(&format!("dialog:{}", tr!(app, "prefs.parameter_list_rows")), response.rect);
                });
            });
            for (setting, help, target, legacy) in [
                (
                    setting::default_units_for_imports as fn(&mut SolveApp, &mut egui::Ui) -> egui::Response,
                    "prefs.default_units_for_imports_tip",
                    "default_units_for_imports",
                    "Open STEP and other files in the units of new designs",
                ),
                (arrow_setting, "prefs.step_arrows_tip", "step_values", "Step values with the arrow keys and the wheel"),
                (wheel_setting, "prefs.step_wheel_tip", "step_values_wheel", "Change values with the mouse wheel"),
                (
                    setting::value_boxes_in_view,
                    "prefs.value_boxes_in_view_tip",
                    "value_boxes_in_view",
                    "Show values beside their handles in the view",
                ),
            ] {
                ui.horizontal_wrapped(|ui| {
                    let response = setting(app, ui);
                    let wheel_steps = target == "step_values_wheel" && app.preferences.wheel_steps_values();
                    let help = if wheel_steps && app.preferences.wheel_focused_only { "prefs.wheel_focused_only_tip" } else { help };
                    let response = response.backing_on_hover_text(app.tr_by_id(help));
                    crate::scenario::publish_target(&format!("prefs:{target}"), response.rect);
                    crate::scenario::publish_target(&format!("dialog:{legacy}"), response.rect);
                    if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                        ui_kit::help_icon(ui, app.tr_by_id(help));
                    }
                    if wheel_steps {
                        let mut choice = usize::from(app.preferences.wheel_focused_only);
                        let options = [tr!(app, "prefs.wheel_on_hover"), tr!(app, "prefs.wheel_focused_only")];
                        let segments = ui_kit::Segments {
                            intrinsic: true,
                            targets: &["prefs:wheel_focused_only:hover", "prefs:wheel_focused_only:focused"],
                            ..Default::default()
                        };
                        if ui_kit::segmented(ui, &mut choice, &options, segments) {
                            app.preferences.wheel_focused_only = choice == 1;
                        }
                    }
                });
                if target == "step_values" {
                    fine_step_key(app, ui);
                }
            }
        });
        // When SMLib's full check runs while features are computed (`diagnostics.validation`).
        ui_kit::settings_section(ui, "validation", tr!(app, "prefs.validation"), |ui| {
            use solidcraft_engine::kernel::Validation;
            let label = |v: &Validation| match v {
                Validation::EachStep => "prefs.validation.each_step",
                Validation::EachFeature => "prefs.validation.each_feature",
                Validation::Off => "prefs.validation.off",
            };
            let labels: Vec<String> = Validation::ALL.iter().map(|v| app.tr_by_id(label(v)).to_string()).collect();
            let options: Vec<&str> = labels.iter().map(String::as_str).collect();
            let mut selected = Validation::ALL.iter().position(|v| *v == app.preferences.validation).unwrap_or(1);
            ui_kit::row(ui, tr!(app, "prefs.validation.label"), |ui| {
                ui_kit::segmented(ui, &mut selected, &options, ui_kit::Segments { intrinsic: true, ..Default::default() });
            });
            if let Some(v) = Validation::ALL.get(selected) {
                app.preferences.validation = *v;
            }
            ui_kit::text(ui, tr!(app, "prefs.validation_note"), ui_kit::Text::Hint("validation"));
        });
        ui_kit::settings_section(ui, "drawings", tr!(app, "prefs.drawings"), |ui| {
            ui_kit::settings_form(ui, t.space_24 * 7.0 + t.space_2, |ui| {
                ui_kit::row(ui, tr!(app, "ui.projection_of_new_drawings"), |ui| {
                    let projections = [Projection::First, Projection::Third];
                    let labels = [tr!(app, "ui.first_angle"), tr!(app, "ui.third_angle")];
                    let mut selected = projections.iter().position(|p| *p == app.preferences.default_projection).unwrap_or(1);
                    let locked = app.policy.locks("default_projection");
                    crate::policy::row(ui, locked, |ui| {
                        ui_kit::segmented(ui, &mut selected, &labels, ui_kit::Segments { intrinsic: true, ..Default::default() })
                    });
                    if let Some(projection) = projections.get(selected) {
                        app.preferences.default_projection = *projection;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let help = tr!(app, "prefs.warn_other_projection_help");
                    let response = setting::warn_other_projection(app, ui).backing_on_hover_text(help);
                    crate::scenario::publish_target("prefs:warn_other_projection", response.rect);
                    if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                        ui_kit::help_icon(ui, help);
                    }
                });
                // Each kind's built-ins, by size: the kind is the row's, so each shows its paper's title.
                // A template file chosen (#22120) is the list's first entry, by its file name; Choose
                // File… picks one.
                let can_browse = app.services.pick_open.is_some();
                let mut browse = None;
                let part_locked = app.policy.locks("part_drawing_template");
                let assembly_locked = app.policy.locks("assembly_drawing_template");
                let p = &mut app.preferences;
                for (label, id, chosen, assembly, locked) in [
                    ("ui.template_for_new_part_drawings", "pref_part_drawing_template", &mut p.part_drawing_template, false, part_locked),
                    (
                        "ui.template_for_new_assembly_drawings",
                        "pref_assembly_drawing_template",
                        &mut p.assembly_drawing_template,
                        true,
                        assembly_locked,
                    ),
                ] {
                    let file = super::is_template_file(chosen).then(|| chosen.clone());
                    let mut names: Vec<String> = super::templates_for(assembly).into_iter().map(str::to_string).collect();
                    let mut titles: Vec<String> = names.iter().filter_map(|name| template::title(name)).collect();
                    if let Some(file) = &file {
                        let shown = std::path::Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| file.clone());
                        names.insert(0, file.clone());
                        titles.insert(0, tr!("ui.template_file_entry", name = &shown));
                    }
                    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
                    // Choose File… at the right, as the folder rows' Browse; the dropdown fills the rest.
                    ui_kit::row(ui, solidcraft_ui_text::tr_by_id(label), |ui| {
                        crate::policy::row(ui, locked, |ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if can_browse {
                                    let response = ui_kit::button(ui, tr!("ui.template_file_choose"), ui_kit::Button::Normal);
                                    crate::scenario::publish_target(&format!("prefs:{id}:choose_file"), response.rect);
                                    if response.clicked() {
                                        browse = Some(assembly);
                                    }
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    let mut selected = names.iter().position(|name| name == chosen).unwrap_or(0);
                                    let response = ui_kit::dropdown(ui, id, &mut selected, &titles);
                                    if let Some(file) = &file {
                                        response.on_hover_text(file.as_str());
                                    }
                                    if let Some(name) = names.get(selected) {
                                        chosen.clone_from(name);
                                    }
                                });
                            });
                        });
                    });
                }
                if let Some(assembly) = browse {
                    let session = app.prefs_window.session();
                    app.pick_open_for(&[solidcraft_engine::io::TEMPLATE_EXT, solidcraft_engine::io::DRAWING_EXT, "json"], move |app, path| {
                        // Preferences closed (Cancel or OK) while the dialog was open: its answer
                        // belongs to nothing any more, also once Preferences is opened again.
                        if app.prefs_window.session() != session {
                            return;
                        }
                        let Some(path) = path.filter(|path| super::is_template_file(path)) else { return };
                        let p = &mut app.preferences;
                        *(if assembly { &mut p.assembly_drawing_template } else { &mut p.part_drawing_template }) = path;
                    });
                }
                let label = tr!(app, "ui.sheet_page.colour").to_owned();
                ui_kit::row(ui, &label, |ui| crate::drawing_sheet_page::colour_choice(app, ui));
                crate::drawing_sheet_page::line_colour_rows(app, ui);
                let label = tr!(app, "ui.drawing_sheets.visibility").to_string();
                ui_kit::row(ui, &label, |ui| crate::drawing_workspace::sheets_visibility_choice(app, ui));
                setting::drawing_calibration(app, ui);
            });
            crate::drawing_sheet_page::calibration_bar(app, ui);
            ui_kit::text(ui, tr!(app, "ui.sheet_page.calibration_note"), ui_kit::Text::Hint("drawing_calibration"));
        });
        ui_kit::settings_section(ui, "orientation", tr!(app, "prefs.orientation"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = t.space_10;
                for (id, label, y_up) in [("z", "Z up", false), ("y", "Y up", true)] {
                    let subtitle = Some(if id == "z" { tr!(app, "prefs.default") } else { "" });
                    let response = ui_kit::option_card(
                        ui,
                        app.tr_label(label),
                        subtitle,
                        app.preferences.up_axis == id,
                        true,
                        ui_kit::PreferenceFigure::UpAxis(y_up),
                    );
                    crate::scenario::publish_target(&format!("prefs:up_axis:{id}"), response.rect);
                    if response.clicked() {
                        app.preferences.up_axis = id.into();
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                let response = setting::offer_stand_up(app, ui).backing_on_hover_text(tr!(app, "prefs.stand_up_note"));
                crate::scenario::publish_target("prefs:offer_stand_up", response.rect);
                if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                    ui_kit::help_icon(ui, tr!(app, "prefs.stand_up_note"));
                }
            });
        });
        ui_kit::settings_section(ui, "imported_files", tr!(app, "prefs.design_tools.imported_files"), |ui| {
            ui_kit::settings_form(ui, label_width, |ui| {
                ui_kit::settings_row_help(ui, tr!(app, "prefs.stand_up_unknown"), tr!(app, "prefs.stand_up_unknown_note"), |ui| {
                    let offered = app.preferences.offer_stand_up;
                    ui.add_enabled_ui(offered, |ui| {
                        ui_kit::settings_control_width(ui, t.space_24 * 8.0 + t.space_8, |ui| {
                            let mut selected = StandUpUnknown::ALL.iter().position(|v| *v == app.preferences.stand_up_unknown).unwrap_or(1);
                            let options =
                                [tr!(app, "prefs.design_tools.ask"), tr!(app, "prefs.design_tools.note"), tr!(app, "prefs.design_tools.off")];
                            let response = ui_kit::dropdown(ui, "pref_stand_up_unknown", &mut selected, &options);
                            crate::scenario::publish_target("prefs:stand_up_unknown", response.rect);
                            crate::scenario::publish_target("dialog:For files from unknown programs", response.rect);
                            for (choice, option) in StandUpUnknown::ALL.iter().zip(options) {
                                if let Some(rect) = crate::scenario::rect_of(&format!("dialog:{}:{option}", tr!(app, "prefs.stand_up_unknown"))) {
                                    crate::scenario::publish_target(&format!("dialog:list:{}", choice.label_id()), rect);
                                }
                            }
                            if let Some(choice) = StandUpUnknown::ALL.get(selected) {
                                app.preferences.stand_up_unknown = *choice;
                            }
                        });
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                let remember = setting::remember_stand_up(app, ui).on_hover_text(tr!(app, "prefs.remember_stand_up_note"));
                crate::scenario::publish_handle("prefs:remember_stand_up", remember.rect.center());
                if ui_kit::button(ui, tr!(app, "prefs.forget_stand_up"), ui_kit::Button::Normal).clicked() {
                    forget_stand_up(app);
                }
            });
            ui.horizontal_wrapped(|ui| {
                let reuse = setting::reuse_imports(app, ui).on_hover_text(tr!(app, "prefs.reuse_imports_note"));
                crate::scenario::publish_handle("prefs:reuse_imports", reuse.rect.center());
                let clear = ui_kit::button(ui, tr!(app, "prefs.clear_imports"), ui_kit::Button::Normal);
                crate::scenario::publish_handle("prefs:clear_imports", clear.rect.center());
                if clear.clicked() {
                    match app.run("file.import_cache_clear", serde_json::json!({})) {
                        Ok(reply) => {
                            let count = reply.get("removed").and_then(serde_json::Value::as_u64).unwrap_or(0).to_string();
                            app.set_status(tr!("prefs.clear_imports_done", count = &count), false);
                        }
                        Err(e) => app.set_status(e.to_string(), true),
                    }
                }
            });
            let unlock = setting::unlock_opened_assemblies(app, ui);
            crate::scenario::publish_target("prefs:unlock_opened_assemblies", unlock.rect);
            let heal = setting::heal_tolerance_defects(app, ui).on_hover_text(tr!(app, "prefs.heal_tolerance_defects_note"));
            crate::scenario::publish_target("prefs:heal_tolerance_defects", heal.rect);
        });
        export_name(app, ui, label_width);
        folders(app, ui, label_width);
        origin_plane_names(app, ui, label_width);
        viewport_grid(app, ui, label_width);
        ui_kit::settings_section(ui, "forms", tr!(app, "prefs.forms"), |ui| {
            let response = setting::forms_drag_feedback(app, ui).backing_on_hover_text(tr!(app, "prefs.forms_drag_feedback_help"));
            crate::scenario::publish_target("prefs:forms_drag_feedback", response.rect);
            if cfg!(not(target_arch = "wasm32")) {
                let response = setting::forms_exact_face_picking(app, ui).backing_on_hover_text(tr!(app, "prefs.forms_exact_face_picking_help"));
                crate::scenario::publish_target("prefs:forms_exact_face_picking", response.rect);
            }
            setting::forms_greedy_selection(app, ui);
            let response = setting::forms_preserve_selection(app, ui).backing_on_hover_text(tr!(app, "prefs.forms_preserve_selection_help"));
            crate::scenario::publish_target("prefs:forms_preserve_selection", response.rect);
            let help = crate::tool_modifiers::mac_key_names(ui.ctx(), tr!(app, "forms.prototype.region_help")).into_owned();
            let response = setting::forms_region_selection(app, ui).backing_on_hover_text(help);
            crate::scenario::publish_target("prefs:forms_region_selection", response.rect);
            setting::forms_match_adjacent(app, ui);
            setting::forms_surface_partition(app, ui);
            let response = setting::forms_mesh_while_dragging(app, ui).backing_on_hover_text(tr!(app, "prefs.forms_mesh_while_dragging_help"));
            crate::scenario::publish_target("prefs:forms_mesh_while_dragging", response.rect);
            ui_kit::settings_form(ui, label_width, |ui| {
                ui_kit::settings_row_help(ui, tr!(app, "prefs.forms_cad_tolerance"), tr!(app, "prefs.forms_cad_tolerance_help"), |ui| {
                    let response = ui_kit::settings_number(ui, &mut app.preferences.forms_cad_tolerance, 0.000001..=1.0, 0.001);
                    crate::scenario::publish_target("prefs:forms_cad_tolerance", response.rect);
                });
            });
        });
        ui_kit::settings_section(ui, "delete_checks", tr!(app, "prefs.delete_checks"), |ui| {
            let to_marker = setting::delete_check_to_marker(app, ui);
            crate::scenario::publish_target("prefs:delete_check_to_marker", to_marker.rect);
            ui.add_enabled_ui(app.preferences.delete_check_to_marker, |ui| {
                let names = setting::delete_names_unchecked(app, ui);
                crate::scenario::publish_target("prefs:delete_names_unchecked", names.rect);
            });
        });
        ui_kit::settings_section(ui, "linked_designs", tr!(app, "prefs.linked_designs"), |ui| {
            let response = setting::update_changed_links(app, ui);
            crate::scenario::publish_target("prefs:update_changed_links", response.rect);
            crate::scenario::publish_target("dialog:Update changed linked designs when a tab comes back", response.rect);
            ui.horizontal_wrapped(|ui| {
                let response = setting::double_click_components(app, ui).backing_on_hover_text(tr!(app, "prefs.design_tools.double_click_help"));
                crate::scenario::publish_target("prefs:double_click_components", response.rect);
                crate::scenario::publish_target("dialog:Double-click a component to activate it, or to edit a linked one in place", response.rect);
                if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                    ui_kit::help_icon(ui, tr!(app, "prefs.design_tools.double_click_help"));
                }
            });
            let response = setting::insert_lists_open_designs(app, ui);
            crate::scenario::publish_target("prefs:insert_lists_open_designs", response.rect);
            crate::scenario::publish_target("dialog:Insert Design lists the designs open in other tabs first", response.rect);
            // Tabs and the Browser's top row named after the design's file (#7267).
            let response = setting::names_from_file(app, ui);
            crate::scenario::publish_target("prefs:names_from_file", response.rect);
        });
        ui_kit::settings_section(ui, "assemblies", tr!(app, "prefs.assemblies"), |ui| {
            let response = setting::joint_moving_first(app, ui);
            crate::scenario::publish_target("prefs:joint_moving_first", response.rect);

            ui.horizontal_wrapped(|ui| {
                let response = setting::joint_drag_trackball(app, ui).backing_on_hover_text(tr!(app, "prefs.joint_drag_trackball_help"));
                crate::scenario::publish_target("prefs:joint_drag_trackball", response.rect);
                if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                    ui_kit::help_icon(ui, tr!(app, "prefs.joint_drag_trackball_help"));
                }
            });
            // Components pasted from another design go to the target's origin (#17621).
            ui.horizontal_wrapped(|ui| {
                let response = setting::paste_components_at_origin(app, ui);
                crate::scenario::publish_target("prefs:paste_components_at_origin", response.rect);
                if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                    ui_kit::help_icon(ui, tr!(app, "prefs.paste_components_at_origin_help"));
                }
            });
        });
        ui_kit::settings_section(ui, "weld_symbol_standard", tr!(app, "ui.weld.standard"), |ui| {
            let ids = solidcraft_engine::doc::weld::SYMBOL_STANDARDS;
            let (labels, _) = crate::weld_panel::symbol::standards();
            let mut selected = ids.iter().position(|id| *id == app.preferences.weld_symbol_standard).unwrap_or(ids.len());
            let locked = app.policy.locks("weld_symbol_standard");
            ui_kit::row(ui, tr!(app, "ui.weld.standard"), |ui| {
                crate::policy::row(ui, locked, |ui| ui_kit::dropdown(ui, "weld_symbol_standard", &mut selected, &labels));
            });
            if let Some(id) = ids.get(selected) {
                app.preferences.weld_symbol_standard = (*id).into();
            }
            ui_kit::text(ui, tr!(app, "ui.weld.standard.help"), ui_kit::Text::Hint("weld_symbol_standard"));
        });
    });
}

/// The file name exports offer (`export_name`), with the name it gives the open design.
fn export_name(app: &mut SolveApp, ui: &mut egui::Ui, label_width: f32) {
    ui_kit::settings_section(ui, "export_name", tr!(app, "prefs.export"), |ui| {
        ui_kit::settings_form(ui, label_width, |ui| {
            let tip = tr!("prefs.export_name_tip", placeholders = &crate::export_name::placeholder_list());
            ui_kit::settings_row_help(ui, tr!(app, "prefs.export_name"), &tip, |ui| {
                let hint = template!(app, "prefs.export_name_hint").to_string();
                let (_, response) = ui_kit::text_field_reserving(ui, &mut app.preferences.export_name, &hint, 0.0);
                crate::scenario::publish_target("prefs:export_name", response.rect);
            });
        });
        if !app.preferences.export_name.trim().is_empty() {
            let body = crate::export_name::first_body(app);
            let sample = crate::export_name::offered(app, body.as_deref(), &app.session.doc.name);
            ui_kit::text(ui, &tr!("prefs.export_name_sample", name = &format!("{sample}.step")), ui_kit::Text::Hint("export_name"));
        }
        // The name of the file Send to Slicer writes (`slicer_file_name`, #16440).
        ui_kit::settings_form(ui, label_width, |ui| {
            let tip = tr!("prefs.slicer_file_name_tip", placeholders = &crate::export_name::placeholder_list());
            ui_kit::settings_row_help(ui, tr!(app, "prefs.slicer_file_name"), &tip, |ui| {
                let hint = template!(app, "prefs.export_name_hint").to_string();
                let (_, response) = ui_kit::text_field_reserving(ui, &mut app.preferences.slicer_file_name, &hint, 0.0);
                crate::scenario::publish_target("prefs:slicer_file_name", response.rect);
            });
        });
        let body = crate::export_name::first_body(app);
        if let Some(sample) = crate::export_name::sent(app, body.as_deref()) {
            ui_kit::text(ui, &tr!("prefs.slicer_file_name_sample", name = &format!("{sample}.3mf")), ui_kit::Text::Hint("slicer_file_name"));
        }
        // GLB export's node tree (#5296); off writes the flat file of SolidCraft 0.40.
        ui.horizontal_wrapped(|ui| {
            let response = setting::glb_export_hierarchy(app, ui);
            crate::scenario::publish_target("prefs:glb_export_hierarchy", response.rect);
            if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                ui_kit::help_icon(ui, tr!(app, "ui.glb_export_hierarchy_help"));
            }
        });
        // STEP assembly export occurrence `:n` index suffixes (#31153).
        ui.horizontal_wrapped(|ui| {
            let response = setting::step_export_instance_suffix(app, ui);
            crate::scenario::publish_target("prefs:step_export_instance_suffix", response.rect);
            if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                ui_kit::help_icon(ui, tr!(app, "ui.step_export_instance_suffix_help"));
            }
        });
    });
}

/// The folders Save and the export dialogs open in (#5522). Only a host that can pick a folder
/// shows them: the web app saves through the browser and has no folders.
fn folders(app: &mut SolveApp, ui: &mut egui::Ui, label_width: f32) {
    if app.services.pick_folder.is_none() {
        return;
    }
    ui_kit::settings_section(ui, "folders", tr!(app, "prefs.folders"), |ui| {
        ui_kit::settings_form(ui, label_width, |ui| {
            folder_row(app, ui, Folder::Designs);
            folder_row(app, ui, Folder::Exports);
            folder_row(app, ui, Folder::InsertDesign);
            folder_row(app, ui, Folder::InsertStep);
            folder_row(app, ui, Folder::InsertMesh);
        });
    });
}

/// One of the folder settings.
#[derive(Clone, Copy)]
enum Folder {
    Designs,
    Exports,
    InsertDesign,
    InsertStep,
    InsertMesh,
}

impl Folder {
    fn value(self, prefs: &mut Prefs) -> &mut String {
        match self {
            Self::Designs => &mut prefs.designs_folder,
            Self::Exports => &mut prefs.exports_folder,
            Self::InsertDesign => &mut prefs.insert_design_folder,
            Self::InsertStep => &mut prefs.insert_step_folder,
            Self::InsertMesh => &mut prefs.insert_mesh_folder,
        }
    }

    /// The setting's name: its label's message id and its scenario target.
    fn name(self) -> &'static str {
        match self {
            Self::Designs => "designs_folder",
            Self::Exports => "exports_folder",
            Self::InsertDesign => "insert_design_folder",
            Self::InsertStep => "insert_step_folder",
            Self::InsertMesh => "insert_mesh_folder",
        }
    }
}

/// A folder setting: the path, typed or chosen with Browse…, and Clear to go back to the folder
/// last used.
fn folder_row(app: &mut SolveApp, ui: &mut egui::Ui, folder: Folder) {
    let name = folder.name();
    let label = app.tr_by_id(&format!("prefs.{name}")).to_string();
    let help = app.tr_by_id(&format!("prefs.{name}_help")).to_string();
    let hint = tr!(app, "prefs.folder_hint").to_string();
    let browse = tr!(app, "prefs.folder_browse").to_string();
    let clear = tr!(app, "ui.clear").to_string();
    ui_kit::settings_row_help(ui, &label, &help, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let response = ui_kit::button(ui, browse, ui_kit::Button::Normal);
            crate::scenario::publish_target(&format!("prefs:{name}:browse"), response.rect);
            if response.clicked() {
                let current = folder.value(&mut app.preferences).clone();
                let session = app.prefs_window.session();
                app.pick_folder(&current, move |app, path| {
                    if let Some(path) = path.filter(|_| app.prefs_window.session() == session) {
                        *folder.value(&mut app.preferences) = path;
                    }
                });
            }
            if !folder.value(&mut app.preferences).is_empty() {
                let response = ui_kit::button(ui, clear, ui_kit::Button::Normal);
                crate::scenario::publish_target(&format!("prefs:{name}:clear"), response.rect);
                if response.clicked() {
                    folder.value(&mut app.preferences).clear();
                }
            }
            let (_, response) = ui_kit::text_field_reserving(ui, folder.value(&mut app.preferences), &hint, 0.0);
            crate::scenario::publish_target(&format!("prefs:{name}"), response.rect);
        });
    });
}

fn viewport_grid(app: &mut SolveApp, ui: &mut egui::Ui, label_width: f32) {
    ui_kit::settings_section(ui, "viewport_grid", tr!(app, "prefs.grid"), |ui| {
        ui_kit::settings_form(ui, label_width, |ui| {
            let match_unit =
                ui_kit::row(ui, tr!(app, "prefs.grid_match_design_unit"), |ui| ui_kit::checkbox(ui, "", &mut app.preferences.grid_match_design_unit))
                    .backing_on_hover_text(tr!(app, "prefs.grid_match_design_unit_hint"));
            crate::scenario::publish_target("prefs:grid_match_design_unit", match_unit.rect);
            ui_kit::row(ui, tr!(app, "prefs.grid_unit"), |ui| {
                let shown = crate::prefs::grid_length_unit(&app.preferences, &app.session.doc.units);
                let mut selected = UNITS.iter().position(|u| **u == *shown).unwrap_or(0);
                ui.add_enabled_ui(!app.preferences.grid_match_design_unit, |ui| {
                    if ui_kit::segmented(
                        ui,
                        &mut selected,
                        UNITS,
                        ui_kit::Segments {
                            intrinsic: true,
                            targets: &[
                                "prefs:grid_units:mm",
                                "prefs:grid_units:cm",
                                "prefs:grid_units:m",
                                "prefs:grid_units:in",
                                "prefs:grid_units:ft",
                            ],
                            ..Default::default()
                        },
                    ) && let Some(unit) = UNITS.get(selected)
                    {
                        app.preferences.grid_units = (*unit).into();
                    }
                })
                .response
            })
            .backing_on_hover_text(tr!(app, "prefs.grid_unit_hint"));
            ui_kit::row(ui, tr!(app, "prefs.grid_step"), |ui| ui_kit::whole_number_field(ui, &mut app.preferences.grid_subdivisions, 2..=1000, ""))
                .backing_on_hover_text(tr!(app, "prefs.grid_subdivisions_hint"));
        });
    });
}

/// These choices change only displayed names; the saved plane IDs remain XY, XZ and YZ.
fn origin_plane_names(app: &mut SolveApp, ui: &mut egui::Ui, label_width: f32) {
    ui_kit::settings_section(ui, "origin_plane_names", tr!(app, "ui.origin"), |ui| {
        let choices: Vec<String> =
            OriginPlaneNames::ALL.iter().map(|names| OriginPlaneNames::PLANES.map(|plane| names.label(plane)).join(" . ")).collect();
        let options: Vec<&str> = choices.iter().map(String::as_str).collect();
        ui_kit::settings_form(ui, label_width, |ui| {
            ui_kit::row(ui, tr!(app, "prefs.origin_plane_names"), |ui| {
                let mut selected = OriginPlaneNames::ALL.iter().position(|names| *names == app.preferences.origin_plane_names).unwrap_or(0);
                if ui_kit::segmented(
                    ui,
                    &mut selected,
                    &options,
                    ui_kit::Segments {
                        intrinsic: true,
                        targets: &["prefs:origin_plane_names:xyz", "prefs:origin_plane_names:top_front_right"],
                        ..Default::default()
                    },
                ) && let Some(names) = OriginPlaneNames::ALL.get(selected)
                {
                    app.preferences.origin_plane_names = *names;
                }
                for (choice, key) in choices.iter().zip(["xyz", "top_front_right"]) {
                    if let Some(rect) = crate::scenario::rect_of(&format!("prefs:origin_plane_names:{key}")) {
                        crate::scenario::publish_target(
                            &format!("dialog:{}:{}", tr!(app, "prefs.origin_plane_names"), choice.replace(" . ", " / ")),
                            rect,
                        );
                    }
                }
            });
            ui_kit::settings_row_help(ui, tr!(app, "prefs.origin_display"), tr!(app, "prefs.origin_display_note"), |ui| {
                let mut selected = OriginDisplay::ALL.iter().position(|display| *display == app.preferences.hide_origin).unwrap_or(0);
                let options = OriginDisplay::ALL.map(|display| app.tr_by_id(display.label_id()));
                if ui_kit::segmented(
                    ui,
                    &mut selected,
                    &options,
                    ui_kit::Segments {
                        intrinsic: true,
                        targets: &["prefs:hide_origin:shown", "prefs:hide_origin:automatic", "prefs:hide_origin:hidden"],
                        ..Default::default()
                    },
                ) && let Some(display) = OriginDisplay::ALL.get(selected)
                {
                    app.preferences.hide_origin = *display;
                }
            });
            // (#21191) how large the planes' squares are drawn, as a share of their default size
            ui_kit::row(ui, tr!(app, "prefs.origin_plane_size"), |ui| {
                let response = ui_kit::slider(
                    ui,
                    &mut app.preferences.origin_plane_scale,
                    ORIGIN_PLANE_SCALE,
                    ui_kit::Slider { step: Some(0.25), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() },
                );
                crate::scenario::publish_target("prefs:origin_plane_scale", response.rect);
            });
        });
        let response = setting::origin_axes_across_view(app, ui).backing_on_hover_text(tr!(app, "prefs.origin_axes_across_view_help"));
        crate::scenario::publish_target("prefs:origin_axes_across_view", response.rect);
        let response = setting::browser_hover_shows_origin(app, ui).backing_on_hover_text(tr!(app, "prefs.browser_hover_shows_origin_help"));
        crate::scenario::publish_target("prefs:browser_hover_shows_origin", response.rect);
    });
}

/// The Length decimals example: 12.5 in `units` (not 12.5 mm), with `decimals`.
pub(super) fn length_decimals_sample(units: &str, decimals: u8) -> String {
    format_length(12.5 / unit_scale(units).0, units, decimals)
}

/// The key held for fine steps, under the stepping it belongs to (#37117). Shown with stepping off
/// too: the dimension window steps then as well.
fn fine_step_key(app: &mut SolveApp, ui: &mut egui::Ui) {
    let help = if app.preferences.fine_step_key == FineStepKey::Shift {
        tr!(app, "prefs.fine_step_key_tip_alt", alt = &FineStepKey::Alt.label()).to_string()
    } else {
        tr!(app, "prefs.fine_step_key_tip", shift = &FineStepKey::Shift.label()).to_string()
    };
    ui_kit::settings_row_help(ui, tr!(app, "prefs.fine_step_key"), &help, |ui| {
        let labels = FineStepKey::ALL.map(FineStepKey::label);
        let options = labels.each_ref().map(String::as_str);
        let mut choice = FineStepKey::ALL.iter().position(|k| *k == app.preferences.fine_step_key).unwrap_or(0);
        let targets = &["prefs:fine_step_key:alt", "prefs:fine_step_key:shift", "prefs:fine_step_key:ctrl"];
        if ui_kit::segmented(ui, &mut choice, &options, ui_kit::Segments { intrinsic: true, targets, ..Default::default() })
            && let Some(key) = FineStepKey::ALL.get(choice)
        {
            app.preferences.fine_step_key = *key;
        }
    });
}
