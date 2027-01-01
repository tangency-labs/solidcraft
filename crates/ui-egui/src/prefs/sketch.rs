//! Sketch and selection preferences with shared figures and the live modifier legend.
use solidcraft_engine::PickMode;

use super::*;

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_page(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui_kit::settings_heading_with_tag(ui, tr!(app, "prefs.structure.sketch"), tr!(app, "prefs.sketch.note"), Some(crate::settings_profiles::tag));
        snapping(app, ui);
        drawing(app, ui);
        opening(app, ui);
        marks(app, ui);
        selecting(app, ui);
    });
}

fn snapping(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui_kit::settings_section(ui, "sketch", tr!(app, "prefs.sketch.snapping_guides"), |ui| {
        let available = ui.available_width();
        let figure_width = t.space_24 * 5.0;
        let labels_width = [
            "prefs.sketch.tracking_guides",
            "prefs.sketch.tracking_points",
            "prefs.sketch.recent_snap",
            "prefs.sketch.align_points",
            "prefs.sketch.snap_to_visible_grid",
        ]
        .into_iter()
        .map(|id| check_width(ui, app.tr_by_id(id), true))
        .fold(0.0, f32::max);
        let controls_width = if available >= figure_width + t.space_14 + labels_width { available - figure_width - t.space_14 } else { available };
        ui_kit::settings_search::fold_empty(ui, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
                ui.spacing_mut().item_spacing.x = t.space_14;
                if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(figure_width.min(available), t.space_24 * 2.0 + t.space_16), egui::Sense::hover());
                    ui_kit::paint_sketch_guides(&ui.painter_at(rect), rect);
                }
                ui.allocate_ui_with_layout(egui::vec2(controls_width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    check(
                        ui,
                        "sketch_tracking_guides",
                        "prefs.sketch.tracking_guides",
                        Some("prefs.sketch.tracking_guides_note"),
                        &mut app.preferences.sketch_tracking_guides,
                    );
                    ui_kit::settings_search::enabled_group(ui, app.preferences.sketch_tracking_guides, |ui| {
                        check(
                            ui,
                            "sketch_tracking_points",
                            "prefs.sketch.tracking_points",
                            Some("prefs.sketch_tracking_points_note"),
                            &mut app.preferences.sketch_tracking_points,
                        );
                    });
                    check(
                        ui,
                        "sketch_recent_snap",
                        "prefs.sketch.recent_snap",
                        Some("prefs.sketch_recent_snap_note"),
                        &mut app.preferences.sketch_recent_snap,
                    );
                    check(
                        ui,
                        "sketch_align_points",
                        "prefs.sketch.align_points",
                        Some("prefs.sketch.align_points_note"),
                        &mut app.preferences.sketch_align_points,
                    );
                    check(
                        ui,
                        "sketch_snap_to_visible_grid",
                        "prefs.sketch.snap_to_visible_grid",
                        Some("prefs.sketch_snap_to_visible_grid_note"),
                        &mut app.preferences.sketch_snap_to_visible_grid,
                    );
                    setting::sketch_square_rectangles(app, ui);
                });
            });
        });
        let label_width = ui_kit::ContentWidth::label(ui, tr!(app, "prefs.hold_stop_snapping"));
        ui_kit::settings_form(ui, label_width, |ui| {
            ui_kit::row(ui, tr!(app, "prefs.hold_stop_snapping"), |ui| {
                ui_kit::settings_control_width(ui, t.space_24 * 8.0 + t.space_8, |ui| {
                    let combo = &mut app.preferences.suppress_sketch_snap;
                    let response = ui_kit::dropdown_menu(ui, "pref_suppress_sketch_snap", &combo.shown_label(), |ui| {
                        for choice in ModifierCombo::SNAP_SUPPRESS_CHOICES {
                            if ui_kit::list_picker(ui, &choice.label(), &choice.shown_label(), *combo == choice).clicked() {
                                *combo = choice;
                            }
                        }
                    })
                    .backing_on_hover_text(tr!("prefs.snap_drawing_note"));
                    crate::scenario::publish_target("prefs:suppress_sketch_snap", response.rect);
                });
            });
        });
    });
}

fn drawing(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui_kit::settings_section(ui, "drawing", tr!(app, "prefs.sketch.drawing"), |ui| {
        let left_labels = [
            "prefs.line_drag_draws_one",
            "prefs.line_hover_tangent_arc",
            "prefs.sketch.center_arc",
            "prefs.sketch_construction_lines",
            "prefs.construction_line_classic",
            "prefs.sketch_mirror_auto_line",
            "prefs.region_pick_takes_holes",
            "prefs.sketch.ellipse_axes",
            "prefs.sketch.auto_dimensions",
            "prefs.sketch.auto_locate",
            "ui.first_dimension_scales",
            "ui.first_dimension_scales_about_origin",
        ];
        let right_labels = [
            "prefs.sketch.shortcut_again_ends_tool",
            "prefs.sketch.shortcut_cycles_modes",
            "prefs.ribbon_click_ends_tool",
            "ui.project_face_edges_sketch",
            "ui.project_references_construction",
            "prefs.sketch.project_options",
            "prefs.sketch.cursor_coordinates",
        ];
        let natural = [left_labels.as_slice(), right_labels.as_slice()]
            .map(|labels| labels.iter().map(|id| check_width(ui, app.tr_by_id(id), true)).fold(0.0, f32::max));
        let available = ui.available_width();
        let gap = t.space_24 + t.space_8;
        let two_columns = available >= t.space_24 * 20.0 + gap && !crate::ui_kit::settings_search::suppress_chrome(ui);
        let left = if two_columns { (available - gap) * natural[0] / (natural[0] + natural[1]).max(1.0) } else { available };
        let right = if two_columns { available - gap - left } else { available };
        // While searching, the columns keep their space only when one of their checkboxes matched:
        // a hidden row still leaves its spacing, which stacked into a gap above a match further down
        // (Window steps).
        let before = crate::ui_kit::settings_search::hits(ui);
        let mut detached = crate::ui_kit::settings_search::querying(ui)
            .then(|| crate::ui_kit::settings_search::detached_child(ui, "prefs-sketch-drawing-columns", false));
        let columns = match detached.as_mut() {
            Some(child) => child,
            None => &mut *ui,
        };
        columns.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(egui::vec2(left, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                check(
                    ui,
                    "line_drag_draws_one",
                    "prefs.line_drag_draws_one",
                    Some("prefs.line_drag_draws_one_note"),
                    &mut app.preferences.line_drag_draws_one,
                );
                check(
                    ui,
                    "line_hover_tangent_arc",
                    "prefs.line_hover_tangent_arc",
                    Some("prefs.line_hover_tangent_arc_note"),
                    &mut app.preferences.line_hover_tangent_arc,
                );
                check(
                    ui,
                    "center_arc_follows_cursor",
                    "prefs.sketch.center_arc",
                    Some("ui.center_arc_follows_cursor_tip"),
                    &mut app.preferences.center_arc_follows_cursor,
                );
                check(ui, "sketch_construction_lines", "prefs.sketch_construction_lines", None, &mut app.preferences.sketch_construction_lines)
                    .backing_on_hover_text(tr!(app, "prefs.sketch_construction_lines_tip"));
                check(
                    ui,
                    "construction_line_classic",
                    "prefs.construction_line_classic",
                    Some("prefs.construction_line_classic_note"),
                    &mut app.preferences.construction_line_classic,
                );
                check(ui, "sketch_mirror_auto_line", "prefs.sketch_mirror_auto_line", None, &mut app.preferences.sketch_mirror_auto_line)
                    .backing_on_hover_text(tr!(app, "prefs.sketch_mirror_auto_line_tip"));
                check(
                    ui,
                    "region_pick_takes_holes",
                    "prefs.region_pick_takes_holes",
                    Some("prefs.region_pick_takes_holes_note"),
                    &mut app.preferences.region_pick_takes_holes,
                );
                check(ui, "ellipse_axes", "prefs.sketch.ellipse_axes", Some("prefs.sketch.ellipse_axes_note"), &mut app.preferences.ellipse_axes);
                check(
                    ui,
                    "sketch_auto_dimensions",
                    "prefs.sketch.auto_dimensions",
                    Some("prefs.sketch.auto_dimensions_note"),
                    &mut app.preferences.sketch_auto_dimensions,
                );
                ui_kit::settings_search::enabled_group(ui, app.preferences.sketch_auto_dimensions, |ui| {
                    check(
                        ui,
                        "sketch_auto_locate",
                        "prefs.sketch.auto_locate",
                        Some("prefs.sketch.auto_locate_note"),
                        &mut app.preferences.sketch_auto_locate,
                    );
                });
                check(
                    ui,
                    "first_dimension_scales",
                    "ui.first_dimension_scales",
                    Some("ui.first_dimension_scales_tip"),
                    &mut app.preferences.first_dimension_scales,
                );
                ui_kit::settings_search::enabled_group(ui, app.preferences.first_dimension_scales, |ui| {
                    check(
                        ui,
                        "first_dimension_scales_about_origin",
                        "ui.first_dimension_scales_about_origin",
                        Some("ui.first_dimension_scales_about_origin_tip"),
                        &mut app.preferences.first_dimension_scales_about_origin,
                    );
                });
            });
            ui.allocate_ui_with_layout(egui::vec2(right, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                check(
                    ui,
                    "shortcut_again_ends_tool",
                    "prefs.sketch.shortcut_again_ends_tool",
                    Some("prefs.sketch.shortcut_again_ends_tool_tip"),
                    &mut app.preferences.shortcut_again_ends_tool,
                );
                check(
                    ui,
                    "shortcut_cycles_modes",
                    "prefs.sketch.shortcut_cycles_modes",
                    Some("prefs.sketch.shortcut_cycles_modes_tip"),
                    &mut app.preferences.shortcut_cycles_modes,
                );
                check(
                    ui,
                    "ribbon_click_ends_tool",
                    "prefs.ribbon_click_ends_tool",
                    Some("prefs.ribbon_click_ends_tool_note"),
                    &mut app.preferences.ribbon_click_ends_tool,
                );
                let mut auto = app.session.auto_project;
                if check(ui, "auto_project", "ui.project_face_edges_sketch", None, &mut auto)
                    .backing_on_hover_text(tr!(app, "ui.project_face_edges_sketch_tip"))
                    .changed()
                {
                    let _ = app.run("sketch.auto_project", json!({"value": auto}));
                }
                check(
                    ui,
                    "project_construction",
                    "ui.project_references_construction",
                    Some("ui.project_references_construction_note"),
                    &mut app.session.project_construction,
                );
                check(
                    ui,
                    "project_options_dialog",
                    "prefs.sketch.project_options",
                    Some("prefs.project_options_dialog_note"),
                    &mut app.preferences.project_options_dialog,
                );
                check(
                    ui,
                    "sketch_move_classic",
                    "prefs.sketch_move_classic",
                    Some("prefs.sketch_move_classic_note"),
                    &mut app.preferences.sketch_move_classic,
                );
                check(
                    ui,
                    "sketch_cursor_coordinates",
                    "prefs.sketch.cursor_coordinates",
                    Some("prefs.sketch.cursor_coordinates_note"),
                    &mut app.preferences.sketch_cursor_coordinates,
                );
                setting::sketch_tool_hints(app, ui).backing_on_hover_text(tr!("prefs.sketch.tool_hints_note"));
            });
        });
        if let Some(child) = detached {
            crate::ui_kit::settings_search::commit_search_child(ui, &child, before);
        }
        dimension_values(app, ui, t.space_24 * 8.0 + t.space_8);
        dimension_appearance(app, ui, t.space_24 * 8.0 + t.space_8);
        sketch_size(app, ui, t.space_24 * 8.0 + t.space_8);
    });
}

/// The most points or curves one sketch holds (#10874): a dense SVG or DXF drawing needs more
/// than the default.
fn sketch_size(app: &mut SolveApp, ui: &mut egui::Ui, label_width: f32) {
    use solidcraft_engine::sketch::limits::{CEILING_POINTS, DEFAULT_POINTS};
    let label = tr!(app, "prefs.sketch.max_points").to_string();
    let unit = tr!(app, "prefs.sketch.max_points_unit").to_string();
    ui_kit::settings_block_hint(ui, &label, tr!(app, "prefs.sketch.max_points_note"), label_width, |ui| {
        ui.horizontal(|ui| {
            let t = Tokens::get();
            ui.spacing_mut().item_spacing.x = t.space_4;
            let field = ui
                .scope(|ui| {
                    ui.spacing_mut().interact_size.x = t.space_24 * 3.0;
                    ui_kit::number_field(ui, &mut app.preferences.max_sketch_points, DEFAULT_POINTS..=CEILING_POINTS, 100.0, "")
                })
                .inner;
            crate::scenario::publish_rect("prefs:max_sketch_points", field.rect);
            ui_kit::settings_inline_note(ui, &unit);
        });
    });
}

fn opening(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui_kit::settings_section(ui, "opening_closing", tr!(app, "prefs.sketch.opening_closing"), |ui| {
        check(
            ui,
            "sketch_face_activates_part",
            "prefs.sketch_face_activates_part",
            Some("prefs.sketch_face_activates_part_note"),
            &mut app.preferences.sketch_face_activates_part,
        );
        check(
            ui,
            "sketch_open_look_at",
            "prefs.sketch_open_look_at",
            Some("prefs.sketch_open_look_at_note"),
            &mut app.preferences.sketch_open_look_at,
        );
        check(
            ui,
            "escape_twice_finishes_sketch",
            "prefs.sketch.escape_twice_finishes",
            Some("prefs.sketch.escape_twice_finishes_note"),
            &mut app.preferences.escape_twice_finishes_sketch,
        );
        picture_group(ui, tr!(app, "prefs.sketch_exit_view"), |ui| {
            let label = tr!(app, "prefs.sketch_exit_view");
            let mut indexed = crate::ui_kit::settings_search::texts_hit(ui, &[label]);
            if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                ui_kit::section_heading(ui, label);
            }
            let cards = ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(t.space_10, t.space_10);
                let width = (t.space_24 * 8.0 + t.space_4).min(ui.max_rect().width());
                for (choice, key, label_id, sub, figure) in [
                    (
                        SketchExitView::Previous,
                        "previous",
                        "prefs.sketch.exit_previous",
                        "",
                        ui_kit::paint_sketch_exit_previous as fn(&egui::Painter, egui::Rect),
                    ),
                    (SketchExitView::Keep, "keep", "prefs.sketch.exit_keep", tr!(app, "prefs.default"), ui_kit::paint_sketch_exit_keep),
                    (
                        SketchExitView::UnlessRotated,
                        "unless_rotated",
                        "prefs.sketch.exit_unless_rotated",
                        tr!(app, "prefs.sketch.unless_turned_note"),
                        ui_kit::paint_sketch_exit_unless_turned,
                    ),
                ] {
                    let response = ui_kit::picture_card(
                        ui,
                        &ui_kit::Card {
                            label: app.tr_by_id(label_id),
                            sub: Some(sub),
                            selected: app.preferences.sketch_exit_view == choice,
                            enabled: true,
                            options: None,
                            check: false,
                            aspect: 120.0 / 64.0,
                            figure: &figure,
                        },
                        width,
                    )
                    .backing_on_hover_text(tr!(app, "prefs.sketch_exit_view_note"));
                    crate::scenario::publish_target(&format!("prefs:sketch_exit_view:{key}"), response.rect);
                    crate::scenario::publish_target(&format!("dialog:list:{}", choice.label_id()), response.rect);
                    if app.preferences.sketch_exit_view == choice {
                        crate::scenario::publish_target("prefs:sketch_exit_view", response.rect);
                        crate::scenario::publish_target("dialog:When a sketch ends", response.rect);
                    }
                    let option = app.tr_by_id(label_id);
                    if !indexed && crate::ui_kit::settings_search::texts_hit(ui, &[option]) {
                        crate::ui_kit::settings_search::remember(ui, option, response.rect);
                        indexed = true;
                    }
                    crate::ui_kit::settings_search::follow(ui, option, response.rect);
                    if response.clicked() {
                        app.preferences.sketch_exit_view = choice;
                    }
                }
            });
            crate::scenario::publish_rect("prefs:sketch_exit_view:choices", cards.response.rect);
            crate::ui_kit::settings_search::remember(ui, label, cards.response.rect);
            crate::ui_kit::settings_search::follow(ui, label, cards.response.rect);
        });
    });
}

fn marks(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui_kit::settings_section(ui, "marks", tr!(app, "prefs.sketch.marks"), |ui| {
        ui_kit::settings_search::fold_empty(ui, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(t.space_10, t.space_10);
                let available = ui.available_width();
                let gap = ui.spacing().item_spacing.x;
                let nominal = t.space_24 * 8.0 + t.space_16;
                let fitted = (available - gap * 2.0) / 3.0;
                let width = if fitted >= nominal { fitted } else { nominal.min(available) };
                // Round down to whole device pixels so three borders fit along with both gaps.
                let ppp = ui.ctx().pixels_per_point().max(0.5);
                let width = (width.max(0.0) * ppp).floor() / ppp;
                for (key, label, help, value, figure) in [
                    (
                        "sketch_state_icons",
                        "prefs.sketch.state_icons",
                        "prefs.sketch_state_icons_note",
                        &mut app.preferences.sketch_state_icons,
                        ui_kit::paint_sketch_state_icons as fn(&egui::Painter, egui::Rect),
                    ),
                    (
                        "sketch_conflict_colour",
                        "prefs.sketch.conflict_colour",
                        "prefs.sketch_conflict_colour_note",
                        &mut app.preferences.sketch_conflict_colour,
                        ui_kit::paint_sketch_conflict,
                    ),
                    (
                        "hide_constraint_glyphs_zoomed_out",
                        "prefs.sketch.hide_glyphs",
                        "prefs.hide_constraint_glyphs_zoomed_out_note",
                        &mut app.preferences.hide_constraint_glyphs_zoomed_out,
                        ui_kit::paint_sketch_hide_glyphs,
                    ),
                ] {
                    let response = ui_kit::toggle_tile(
                        ui,
                        &ui_kit::Card {
                            label: solidcraft_ui_text::tr_by_id(label),
                            sub: None,
                            selected: *value,
                            enabled: true,
                            options: None,
                            check: false,
                            aspect: 120.0 / 64.0,
                            figure: &figure,
                        },
                        width,
                    )
                    .backing_on_hover_text(solidcraft_ui_text::tr_by_id(help));
                    targets(key, &response);
                    if response.clicked() {
                        *value = !*value;
                    }
                }
            });
        });
        check(ui, "sketch_state_marks", "prefs.sketch_state_marks", Some("prefs.sketch_state_marks_note"), &mut app.preferences.sketch_state_marks);
        // Larger constraint glyphs, readable at any zoom (#10794).
        let label_width = ui_kit::ContentWidth::label(ui, tr!(app, "prefs.constraint_glyph_size"))
            .max(ui_kit::ContentWidth::label(ui, tr!(app, "prefs.sketch_line_thickness")) + t.space_16 + t.space_4);
        ui_kit::settings_form(ui, label_width, |ui| {
            setting::constraint_glyph_scale(app, ui).backing_on_hover_text(tr!(app, "prefs.constraint_glyph_size_note"));
            sketch_line_thickness(app, ui);
        });
    });
}

/// How thick sketch curves are drawn, in percent, for screens the usual width is hard to see on (#12374).
fn sketch_line_thickness(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::settings_row_help(ui, tr!(app, "prefs.sketch_line_thickness"), tr!(app, "prefs.sketch_line_thickness_note"), |ui| {
        let scales = crate::prefs::SKETCH_LINE_SCALE;
        let mut percent = app.preferences.sketch_line_scale * 100.0;
        let options = ui_kit::Slider { step: Some(25.0), format: |v| format!("{v:.0}%"), ..Default::default() };
        let response = ui_kit::slider(ui, &mut percent, scales.start() * 100.0..=scales.end() * 100.0, options);
        if response.changed() {
            app.preferences.sketch_line_scale = (percent / 100.0).clamp(*scales.start(), *scales.end());
        }
        crate::scenario::publish_rect("prefs:sketch_line_thickness", response.rect);
    });
}

fn selecting(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    ui_kit::settings_section(ui, "selection", tr!(app, "prefs.selecting"), |ui| {
        picture_group(ui, tr!(app, "prefs.sketch.click_selects"), |ui| {
            let label = tr!(app, "prefs.sketch.click_selects");
            let mut indexed = crate::ui_kit::settings_search::texts_hit(ui, &[label]);
            if !crate::ui_kit::settings_search::suppress_chrome(ui) {
                ui_kit::section_heading(ui, label);
            }
            let cards = ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(t.space_10, t.space_10);
                let width = (t.space_24 * 6.0 + t.space_6).min(ui.max_rect().width());
                // The selection mode's two plainest choices; the navigation bar's menu has them all (#4255).
                for (mode, key, label, figure) in [
                    (PickMode::Faces, "faces_edges", "prefs.sketch.faces_edges", ui_kit::paint_select_faces_edges as fn(&egui::Painter, egui::Rect)),
                    (PickMode::Bodies, "bodies", "prefs.sketch.whole_bodies", ui_kit::paint_select_bodies),
                ] {
                    let response = ui_kit::picture_card(
                        ui,
                        &ui_kit::Card {
                            label: app.tr_by_id(label),
                            sub: None,
                            selected: app.ui.pick_mode == mode,
                            enabled: true,
                            options: None,
                            check: false,
                            aspect: 120.0 / 64.0,
                            figure: &figure,
                        },
                        width,
                    );
                    crate::scenario::publish_target(&format!("prefs:pick_bodies:{key}"), response.rect);
                    if mode == PickMode::Bodies {
                        crate::scenario::publish_target("prefs:pick_bodies", response.rect);
                        crate::scenario::publish_target("dialog:Click selects whole bodies", response.rect);
                    }
                    let option = app.tr_by_id(label);
                    if !indexed && crate::ui_kit::settings_search::texts_hit(ui, &[option]) {
                        crate::ui_kit::settings_search::remember(ui, option, response.rect);
                        indexed = true;
                    }
                    crate::ui_kit::settings_search::follow(ui, option, response.rect);
                    if response.clicked() {
                        crate::selection_mode::set(app, mode);
                    }
                }
            });
            crate::scenario::publish_rect("prefs:pick_bodies:choices", cards.response.rect);
            crate::ui_kit::settings_search::remember(ui, label, cards.response.rect);
            crate::ui_kit::settings_search::follow(ui, label, cards.response.rect);
        });
        check(
            ui,
            "selection_shift_add_only",
            "prefs.shift_add_ctrl_toggle",
            Some("ui.selection_shift_add_only_tip"),
            &mut app.preferences.selection_shift_add_only,
        );
        // Draw after the checkbox so the Shift legend reflects this frame's change.
        let click = tr!(app, "prefs.click");
        let shift = tr!(app, "prefs.shift");
        let ctrl = crate::tool_modifiers::ctrl_name_for(crate::tool_modifiers::Platform::of(ui.ctx()));
        let toggle = tr!(app, "prefs.toggle_item");
        ui_kit::settings_bindings(
            ui,
            &[
                (&[click], tr!(app, "prefs.select_one_item")),
                (&[shift, click], if app.preferences.selection_shift_add_only { tr!(app, "prefs.add_item") } else { toggle }),
                (&[ctrl, click], toggle),
            ],
        );
        check(ui, "prefer_free_sketch_points", "prefs.sketch.prefer_free_points", None, &mut app.preferences.prefer_free_sketch_points)
            .backing_on_hover_text(tr!(app, "prefs.sketch.prefer_free_points_tip"));
        selection_distance(app, ui);
        check(
            ui,
            "select_hidden_edges",
            "prefs.select_hidden_edges",
            Some("prefs.select_hidden_edges_help"),
            &mut app.preferences.select_hidden_edges,
        );
        check(
            ui,
            "select_3d_curve_points",
            "prefs.sketch.select_3d_curve_points",
            Some("prefs.sketch.select_3d_curve_points_help"),
            &mut app.preferences.select_3d_curve_points,
        );
        check(
            ui,
            "select_other_hidden",
            "prefs.sketch.select_other_hidden",
            Some("prefs.select_other_hidden_help"),
            &mut app.preferences.select_other_hidden,
        );
        check(
            ui,
            "manipulator_free_alt",
            "prefs.alt_frees_manipulators",
            Some("ui.manipulator_free_alt_tip"),
            &mut app.preferences.manipulator_free_alt,
        );
    });
}

/// How near the pointer must be to an edge or a sketch curve to select it (#42042).
fn selection_distance(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let label = tr!(app, "prefs.selection_distance");
    // The label's column holds the help icon as well.
    let label_width = ui_kit::ContentWidth::label(ui, label) + t.space_16 + t.space_4;
    ui_kit::settings_form(ui, label_width, |ui| {
        ui_kit::settings_row_help(ui, label, tr!(app, "prefs.selection_distance_help"), |ui| {
            let options = ui_kit::Slider { step: Some(1.0), format: |v| format!("{v:.0} px"), ..Default::default() };
            let response = ui_kit::slider(ui, &mut app.preferences.selection_distance, crate::prefs::SELECTION_DISTANCE, options);
            crate::scenario::publish_rect("prefs:selection_distance", response.rect);
        });
    });
}

/// Natural-height picture groups own their search entries without allocating a form label column.
fn picture_group(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let gate = crate::ui_kit::settings_search::block_gate(ui, label, None);
    let before = crate::ui_kit::settings_search::hits(ui);
    let show = gate.as_ref().is_none_or(|gate| gate.show);
    let content = |ui: &mut egui::Ui| {
        let group = ui.scope(|ui| ui_kit::named_control(ui, label, add));
        crate::scenario::publish_rect(&format!("dialog:row:{label}"), group.response.rect);
    };
    if show {
        content(ui);
    } else {
        crate::ui_kit::settings_search::run_hidden(ui, label, content);
    }
    if let Some(gate) = &gate {
        crate::ui_kit::settings_search::block_finish(ui, gate, show, before);
    }
}

fn check_width(ui: &egui::Ui, label: &str, help: bool) -> f32 {
    let t = Tokens::get();
    ui_kit::ContentWidth::label(ui, label) + t.space_14 + t.space_6 + if help { t.space_8 + t.space_12 + 1.0 } else { 0.0 }
}

/// Standard checkbox, its hover help, and its existing field target.
pub(super) fn check(ui: &mut egui::Ui, key: &str, label: &str, help: Option<&str>, value: &mut bool) -> egui::Response {
    let help = help.map(solidcraft_ui_text::tr_by_id);
    let row = |ui: &mut egui::Ui| {
        let t = Tokens::get();
        let show_help = help.is_some() && !crate::ui_kit::settings_search::suppress_chrome(ui);
        let width = (ui.available_width() - if show_help { t.space_8 + t.space_12 + 1.0 } else { 0.0 }).max(0.0).min(check_width(
            ui,
            solidcraft_ui_text::tr_by_id(label),
            false,
        ));
        ui.spacing_mut().item_spacing.x = t.space_8;
        let response = ui
            .allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui_kit::checkbox(ui, solidcraft_ui_text::tr_by_id(label), value)
            })
            .inner;
        targets(key, &response);
        if let Some(help) = help {
            if show_help && response.rect.is_positive() {
                ui_kit::help_icon(ui, help);
            }
            response.backing_on_hover_text(help)
        } else {
            response
        }
    };
    ui_kit::settings_search::fold_empty(ui, |ui| ui.horizontal_top(row).inner)
}

fn targets(key: &str, response: &egui::Response) {
    crate::scenario::publish_target(&format!("prefs:{key}"), response.rect);
    let legacy = match key {
        "sketch_tracking_guides" => "Center and midpoint alignment guides",
        "sketch_tracking_points" => "Alignment guides from end points and corners while drawing",
        "sketch_recent_snap" => "Auto snap to recent centers and midpoints",
        "sketch_align_points" => "Line up with other sketch points while drawing",
        "sketch_auto_dimensions" => "Dimension new shapes",
        "sketch_auto_locate" => "Also place them from the origin (fully constrained)",
        "first_dimension_scales" => "The first dimension scales the drawing",
        "center_arc_follows_cursor" => "Center point arc follows the cursor's direction",
        "shortcut_again_ends_tool" => "Pressing an active tool's shortcut again closes it",
        "shortcut_cycles_modes" => "Pressing a tool's shortcut again switches its mode",
        "project_options_dialog" => "Project options dialog",
        "sketch_state_icons" => "Sketch icons in the color of their state",
        "sketch_conflict_colour" => "Conflicting geometry in the conflict color",
        "hide_constraint_glyphs_zoomed_out" => "Hide constraint glyphs when zoomed out",
        "prefer_free_sketch_points" => "Prefer movable sketch points when points overlap",
        "select_other_hidden" => "Select hidden geometry with Select Other",
        _ => return,
    };
    crate::scenario::publish_target(&format!("dialog:{legacy}"), response.rect);
}

/// Where a dimension's value is typed, and what the window's arrows step lengths and angles by
/// (#7246). The steps only matter in the window, so they wait for it.
fn dimension_values(app: &mut SolveApp, ui: &mut egui::Ui, label_width: f32) {
    let label = tr!(app, "prefs.dimension_values").to_string();
    ui_kit::settings_block_hint(ui, &label, tr!(app, "prefs.dimension_values_note"), label_width, |ui| {
        let options = [tr!(app, "prefs.dimension_values_view"), tr!(app, "prefs.dimension_values_window")];
        let mut selected = usize::from(app.preferences.dimension_input == DimensionInput::Window);
        if ui_kit::settings_segments(ui, &label, &mut selected, &options) {
            app.preferences.dimension_input = if selected == 1 { DimensionInput::Window } else { DimensionInput::View };
        }
    });
    let window = app.preferences.dimension_input == DimensionInput::Window;
    let units = app.session.doc.units.clone();
    let decimals = app.preferences.length_decimals;
    ui_kit::settings_block(ui, tr!(app, "prefs.dimension_steps"), label_width, |ui| {
        ui.add_enabled_ui(window, |ui| {
            ui.horizontal(|ui| {
                let t = Tokens::get();
                ui_kit::settings_control_width(ui, t.form_label_width, |ui| {
                    let p = &mut app.preferences;
                    ui_kit::bounded_length_field(ui, &mut p.dimension_step_mm, &units, decimals, DIMENSION_STEP_MM, 0.1)
                        .backing_on_hover_text(tr!("prefs.dimension_step_length"));
                });
                ui_kit::settings_control_width(ui, t.form_label_width, |ui| {
                    ui_kit::number_field(ui, &mut app.preferences.dimension_step_deg, DIMENSION_STEP_DEG, 0.1, "°")
                        .backing_on_hover_text(tr!("prefs.dimension_step_angle"));
                });
            });
        });
    });
}

/// The size and colour of a sketch dimension's lines, arrows and value (#14121). The size is a
/// factor of the theme's dimension text size; the colour is the theme's or one the user picks.
/// Selection, hover and conflicts keep their own colours.
fn dimension_appearance(app: &mut SolveApp, ui: &mut egui::Ui, label_width: f32) {
    let t = Tokens::get();
    // The custom colour starts at the theme's dimension colour, so switching to Custom changes
    // nothing until the user picks a colour, and stays visible in either theme.
    let theme_colour = {
        let colour = t.dimension.to_array();
        [colour[0], colour[1], colour[2]]
    };
    let size_label = tr!(app, "prefs.dimension_text_size").to_string();
    ui_kit::settings_block_hint(ui, &size_label, tr!(app, "prefs.dimension_text_size_note"), label_width, |ui| {
        let response = ui_kit::slider(
            ui,
            &mut app.preferences.dimension_text_scale,
            DIMENSION_TEXT_SCALE,
            ui_kit::Slider { step: Some(0.05), format: |v| format!("{:.0} %", v * 100.0), ..Default::default() },
        );
        crate::scenario::publish_target("prefs:dimension_text_scale", response.rect);
    });
    let colour_label = tr!(app, "prefs.dimension_colour").to_string();
    ui_kit::settings_block_hint(ui, &colour_label, tr!(app, "prefs.dimension_colour_note"), label_width, |ui| {
        let labels = [tr!(app, "prefs.dimension_colour_theme"), tr!(app, "prefs.dimension_colour_custom")];
        let mut selected = usize::from(app.preferences.dimension_colour.is_some());
        if ui_kit::settings_segments(ui, &colour_label, &mut selected, &labels) {
            app.preferences.dimension_colour = (selected == 1).then_some(theme_colour);
        }
        for (key, caption) in [("theme", labels[0]), ("custom", labels[1])] {
            if let Some(at) = crate::scenario::handle_at(&format!("dialog:{colour_label}:{caption}")) {
                crate::scenario::publish_handle(&format!("prefs:dimension_colour:{key}"), at);
            }
        }
        let enabled = app.preferences.dimension_colour.is_some();
        let mut rgb = app.preferences.dimension_colour.unwrap_or(theme_colour);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let response = ui_kit::color_field(ui, &mut rgb);
                crate::scenario::publish_target("prefs:dimension_colour_picker", response.rect);
                if response.changed() {
                    app.preferences.dimension_colour = Some(rgb);
                }
            });
            let saved = app.preferences.dimension_colour;
            let key = ui.make_persistent_id("sketch_dimension_colour_hex");
            let (last, mut hex) = ui
                .data(|data| data.get_temp::<(Option<[u8; 3]>, String)>(key))
                .unwrap_or_else(|| (saved, crate::dialogs_appearance::hex(saved.unwrap_or(theme_colour))));
            if last != saved {
                hex = crate::dialogs_appearance::hex(saved.unwrap_or(theme_colour));
            }
            ui.add_enabled_ui(saved.is_some(), |ui| {
                ui_kit::settings_control_width(ui, t.space_24 * 4.0, |ui| {
                    let response = ui_kit::cell_editor(ui, key.with("edit"), &mut hex, tr!(app, "color.hex_hint"), false);
                    crate::scenario::publish_target("prefs:dimension_colour_hex", response.rect);
                    if response.changed()
                        && let Some(colour) = crate::dialogs_appearance::parse_color(&json!(hex))
                    {
                        app.preferences.dimension_colour = Some(colour);
                    }
                });
            });
            ui.data_mut(|data| data.insert_temp(key, (app.preferences.dimension_colour, hex)));
        });
        setting::dimension_rim(app, ui);
    });
}
