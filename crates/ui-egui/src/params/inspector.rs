//! Single shared Contextual Inspector rendered in either Right-docked (`avail >= 820 pt`)
//! or Bottom-docked (`avail < 820 pt`) layout, backed by the exact same selection, draft, and
//! autocomplete state as the parameter table.
//!
//! Mockup hygiene enforced: read-only derived `Reads` (Dependencies) and `Used by` chips are
//! clickable navigation links with NO `×` delete buttons; mutable Global Tags chips DO carry `×`.

use serde_json::json;
use solidcraft_engine::doc::expr;
use solidcraft_theme::Tokens;

use super::super::*;
use super::layout::InspectorDock;
use super::model::{RowKind, kind_label, reads, row_kind};
use super::{actions, tags_ui};

pub(in crate::params_dialog) fn show(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    d: &mut ParamsDialog,
    row: &Row,
    all: &[Row],
    dock: InspectorDock,
    size: egui::Vec2,
) {
    let t = Tokens::get();
    let frame = ui_kit::CardSurface(t).frame().outer_margin(egui::Margin::ZERO).inner_margin(egui::Margin::same(t.space_8 as i8));
    let mut navigate_target: Option<String> = None;
    let mut select_feature_name: Option<String> = None;
    let card = ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        frame.show(ui, |ui| {
            let inner_w = (size.x - t.space_8 * 2.0 - 4.0).max(120.0);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().scroll.floating = true;
            ui.spacing_mut().text_edit_width = (inner_w - t.space_8).max(100.0);
            ui.set_min_height((size.y - t.space_8 * 2.0 - 4.0).max(t.control_height * 3.0));
            ui.push_id(("inspect", &row.name), |ui| {
                // Header: close, star, copy-path, full qualified name (plus inline result & slider in Bottom dock).
                let current_expr = d.editing.get(&row.name).cloned().unwrap_or_else(|| row.expression.clone());
                let live_result = if !row.read_only && current_expr != row.expression && (is_text_param(row) || !current_expr.trim().is_empty()) {
                    Some(check_cached(app, d, &current_expr, &row.unit))
                } else {
                    None
                };
                let (result_text, has_error) = match (&live_result, &row.error) {
                    (Some(Err(err)), _) | (None, Some(err)) => (err.clone(), true),
                    (Some(Ok(val)), _) => (val.clone(), false),
                    (None, None) => (show_value(row), false),
                };

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = t.space_4;
                    let close = ui_kit::compact_button(ui, "×", tr!("ui.close"), true, false);
                    crate::scenario::publish_target("params:wb:close", close.rect);
                    if close.clicked() {
                        d.workbench.inspected = None;
                        d.redesign.selected.clear();
                    }
                    let star_glyph = if row.favorite { "★" } else { "☆" };
                    let star = ui_kit::compact_toggle(ui, star_glyph, "Favourite", true, row.favorite);
                    crate::scenario::publish_target("params:wb:favorite", star.rect);
                    if star.clicked() {
                        if !redesign::named(row) && !row.favorite {
                            d.redesign.start_name(row, true);
                        } else {
                            d.error = app.run("parameters.favorite", json!({"name": row.name, "favorite": !row.favorite})).err();
                        }
                    }
                    let copied = d
                        .workbench
                        .copied_path
                        .as_ref()
                        .is_some_and(|(n, frame)| n == &row.name && ui.ctx().cumulative_frame_nr().saturating_sub(*frame) < 90);
                    let copy_tip = if copied { tr!("parameters.inspector.copied") } else { tr!("parameters.inspector.copy_path") };
                    let (copy_rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
                    let copy_btn = ui_kit::icon_button_at(ui, copy_rect, "copy", copy_tip);
                    crate::scenario::publish_target("params:wb:copy_path", copy_btn.rect);
                    if copy_btn.clicked() {
                        ui.ctx().copy_text(row.name.clone());
                        d.workbench.copied_path = Some((row.name.clone(), ui.ctx().cumulative_frame_nr()));
                    }
                    let title = if row.unnamed.is_some() { tr!("parameters.redesign.unnamed_driven") } else { row.name.as_str() };
                    let tip = format!("{title} · {}", kind_label(row));
                    ui.add(egui::Label::new(egui::RichText::new(title).strong().monospace()).truncate()).backing_on_hover_text(tip);
                    if dock == InspectorDock::Bottom {
                        let res_color = if has_error { t.form_error } else { t.form_ink };
                        ui.add(egui::Label::new(egui::RichText::new(format!("= {result_text}")).monospace().strong().color(res_color)).truncate());
                        scrub(app, ui, d, row, 140.0);
                    }
                });

                ui.add_space(t.space_2);
                let body_h = (size.y - t.space_8 * 2.0 - t.control_height - t.space_4).max(t.space_24);
                egui::ScrollArea::vertical()
                    .id_salt(("inspector_scroll", dock))
                    .max_width(inner_w)
                    .min_scrolled_height(0.0)
                    .max_height(body_h)
                    .auto_shrink([true, false])
                    .show(ui, |ui| {
                        ui.set_max_width(inner_w);
                        ui.spacing_mut().item_spacing.y = t.space_4;
                        // Expression editor + Result + Literal slider
                        expression_section(app, ui, d, row, dock, &current_expr, &result_text, has_error);
                        // Clickable Reads (Dependencies) & Used by chips (NO × delete buttons)
                        dependency_section(app, ui, d, row, &mut navigate_target, &mut select_feature_name);
                        // Global Tags editor (mutable chips + autocomplete)
                        tags_ui::inspector_section(app, ui, d, row);
                        // Comment editor
                        comment_section(app, ui, d, row);
                    });
            });
        })
    });
    crate::scenario::publish_rect("params:wb:inspector", card.inner.response.rect);

    if let Some(target) = navigate_target {
        actions::navigate_to_parameter(d, all, &target);
    } else if let Some(feature_name) = select_feature_name
        && let Some(id) = app.session.doc.features.iter().find(|f| f.name == feature_name).map(|f| f.id)
    {
        let _ = app.run("select.set", json!({"items": [{"type": "feature", "id": id}]}));
    }
}

#[allow(clippy::too_many_arguments)]
fn expression_section(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    d: &mut ParamsDialog,
    row: &Row,
    dock: InspectorDock,
    current: &str,
    result_text: &str,
    has_error: bool,
) {
    let t = Tokens::get();
    let res_color = if has_error { t.form_error } else { t.form_ink };

    if dock == InspectorDock::Bottom {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.expression")).color(t.form_dim)));
            let mut expr_draft = current.to_owned();
            if row.read_only {
                ui_kit::text(ui, &row.expression, ui_kit::Text::MonoInline);
            } else {
                let id = ui.make_persistent_id(("inspector_expr", &row.name));
                let w = ui.available_width().max(120.0);
                let resp = ui
                    .allocate_ui(egui::vec2(w, t.control_height), |ui| {
                        ui_kit::cell_editor(ui, id, &mut expr_draft, tr!("parameters.inspector.expression"), has_error)
                    })
                    .inner;
                crate::scenario::publish_target("params:wb:expr", resp.rect);
                let completed = complete(ui, &resp, &mut expr_draft);
                if expr_draft != current {
                    d.editing.insert(row.name.clone(), expr_draft.clone());
                }
                if !completed && (enter_for(ui, resp.has_focus() || resp.lost_focus()) || resp.lost_focus()) && expr_draft != row.expression {
                    redesign::edit_cell(app, ui.ctx(), d, row, "inspector", EXPRESSION, expr_draft);
                }
            }
        });
    } else {
        ui_kit::text(ui, tr!("parameters.inspector.expression"), ui_kit::Text::Hint("insp_expr_lbl"));
        let mut expr_draft = current.to_owned();
        if row.read_only {
            ui_kit::text(ui, &row.expression, ui_kit::Text::MonoCell);
        } else {
            let id = ui.make_persistent_id(("inspector_expr", &row.name));
            let resp = ui_kit::cell_editor(ui, id, &mut expr_draft, tr!("parameters.inspector.expression"), has_error);
            crate::scenario::publish_target("params:wb:expr", resp.rect);
            let completed = complete(ui, &resp, &mut expr_draft);
            if expr_draft != current {
                d.editing.insert(row.name.clone(), expr_draft.clone());
            }
            if !completed && (enter_for(ui, resp.has_focus() || resp.lost_focus()) || resp.lost_focus()) && expr_draft != row.expression {
                redesign::edit_cell(app, ui.ctx(), d, row, "inspector", EXPRESSION, expr_draft);
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_8;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.result")).color(t.form_dim)));
            ui.add(egui::Label::new(egui::RichText::new(result_text).monospace().strong().color(res_color)).truncate());
        });
        scrub(app, ui, d, row, 180.0);
    }
}

fn dependency_section(
    app: &SolveApp,
    ui: &mut egui::Ui,
    d: &ParamsDialog,
    row: &Row,
    navigate_target: &mut Option<String>,
    select_feature_name: &mut Option<String>,
) {
    let t = Tokens::get();
    let expression = d.editing.get(&row.name).unwrap_or(&row.expression);
    let uses = reads(&app.session.doc, row, expression);

    if uses.is_empty() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_8;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.dependencies")).color(t.form_dim)));
            ui.add(egui::Label::new(egui::RichText::new(tr!("None")).color(t.form_dim)));
        });
    } else {
        ui_kit::text(ui, tr!("parameters.inspector.dependencies"), ui_kit::Text::Hint("insp_deps_lbl"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            ui.spacing_mut().item_spacing.y = t.space_2;
            let _names = solidcraft_ui_text::resolved_labels();
            for dep in &uses {
                let chip = ui_kit::button(ui, dep, ui_kit::Button::Normal);
                crate::scenario::publish_target(&format!("params:wb:dep:{dep}"), chip.rect);
                if chip.clicked() {
                    *navigate_target = Some(dep.clone());
                }
            }
        });
    }

    if row.readers.is_empty() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_8;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.used_by")).color(t.form_dim)));
            ui.add(egui::Label::new(egui::RichText::new(tr!("None")).color(t.form_dim)));
        });
    } else {
        ui_kit::text(ui, tr!("parameters.inspector.used_by"), ui_kit::Text::Hint("insp_used_lbl"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            ui.spacing_mut().item_spacing.y = t.space_2;
            let _names = solidcraft_ui_text::resolved_labels();
            for reader in &row.readers {
                let display = reader.strip_prefix("Feature:").unwrap_or(reader);
                let chip = ui_kit::button(ui, display, ui_kit::Button::Normal);
                crate::scenario::publish_target(&format!("params:wb:used_by:{reader}"), chip.rect);
                if chip.clicked() {
                    if let Some(feature) = reader.strip_prefix("Feature:") {
                        *select_feature_name = Some(feature.to_owned());
                    } else {
                        *navigate_target = Some(reader.clone());
                    }
                }
            }
        });
    }
}

fn comment_section(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, row: &Row) {
    ui_kit::text(ui, tr!("Comment"), ui_kit::Text::Hint("insp_comment_lbl"));
    if row.read_only || row.unnamed.is_some() {
        let shown = if row.comment.is_empty() { "—" } else { row.comment.as_str() };
        ui.add(egui::Label::new(shown).truncate()).backing_on_hover_text(&row.comment);
    } else {
        let mut comment = d.comments.get(&row.name).unwrap_or(&row.comment).clone();
        let field = ui_kit::cell_editor(ui, ui.make_persistent_id(("note", &row.name)), &mut comment, tr!("Comment"), false);
        crate::scenario::publish_target("params:wb:comment", field.rect);
        if field.changed() {
            d.comments.insert(row.name.clone(), comment.clone());
        }
        if (field.lost_focus() || enter_for(ui, field.has_focus() || field.lost_focus())) && comment != row.comment {
            redesign::edit_cell(app, ui.ctx(), d, row, "inspector", COMMENT, comment);
        }
    }
}

fn scrub(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, row: &Row, max_width: f32) {
    if row.source != "user" || row_kind(row) != RowKind::Literal {
        return;
    }
    let text = d.editing.get(&row.name).unwrap_or(&row.expression).trim();
    if !expr::is_literal(text) {
        return;
    }
    let raw = text.strip_suffix(&row.unit).unwrap_or(text).trim();
    let Ok(number) = raw.parse::<f64>() else { return };
    let extent = number.abs().max(1.0) * 2.0;
    if !extent.is_finite() {
        return;
    }
    let (mut value, bound) = d.workbench.slider.as_ref().filter(|(n, ..)| *n == row.name).map_or((number, extent), |(_, v, b)| (*v, *b));
    let response = ui
        .allocate_ui(egui::vec2(ui.available_width().min(max_width), Tokens::get().control_height), |ui| {
            ui_kit::slider(ui, &mut value, -bound..=bound, ui_kit::Slider { format: |x| format!("{x:.3}"), show_value: false, ..Default::default() })
        })
        .inner;
    crate::scenario::publish_target("params:wb:inspector_slider", response.rect);
    let pending = d.workbench.slider.as_ref().is_some_and(|(n, ..)| *n == row.name);
    if response.changed() || ((response.drag_stopped() || response.clicked()) && pending) {
        if !response.drag_stopped() && ui.input(|i| i.pointer.any_down()) {
            d.workbench.slider = Some((row.name.clone(), value, bound));
        } else {
            d.workbench.slider = None;
            let edit = if raw == text { value.to_string() } else { format!("{value} {}", row.unit) };
            redesign::edit_cell(app, ui.ctx(), d, row, "inspector", EXPRESSION, edit);
        }
    }
}
