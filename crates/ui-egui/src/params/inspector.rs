//! Single shared Contextual Inspector rendered as a framed sibling card in either Right-docked
//! (`avail >= 820 pt`) or Bottom-docked (`avail < 820 pt`) layout, backed by the exact same
//! selection, draft, and autocomplete state as the parameter table.
//!
//! Mockup hygiene enforced: read-only derived `Dependencies` (`Reads`) and `Used by` chips are
//! clickable navigation pills with NO `×` delete buttons; mutable Global Tags chips DO carry `×`.

use serde_json::json;
use solidcraft_engine::doc::expr;
use solidcraft_theme::Tokens;

use super::super::*;
use super::layout::InspectorDock;
use super::model::{RowKind, expression_badge, kind_label, reads, row_kind};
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
    let outer = match dock {
        InspectorDock::Right => egui::Margin { left: t.space_4 as i8, right: t.space_12 as i8, top: t.space_12 as i8, bottom: t.space_12 as i8 },
        InspectorDock::Bottom => egui::Margin { left: t.space_12 as i8, right: t.space_12 as i8, top: t.space_4 as i8, bottom: t.space_12 as i8 },
        InspectorDock::Hidden => egui::Margin::ZERO,
    };
    let inner_pad = t.space_10;
    let outer_x = f32::from(outer.left) + f32::from(outer.right);
    let outer_y = f32::from(outer.top) + f32::from(outer.bottom);
    let frame = ui_kit::CardSurface(t).frame().outer_margin(outer).inner_margin(egui::Margin::same(inner_pad as i8));
    let mut navigate_target: Option<String> = None;
    let mut select_feature_name: Option<String> = None;
    let card = ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        frame.show(ui, |ui| {
            let inner_w = (size.x - outer_x - inner_pad * 2.0 - 4.0).max(120.0);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().scroll.floating = true;
            ui.spacing_mut().text_edit_width = (inner_w - t.space_4).max(100.0);
            ui.set_min_height((size.y - outer_y - inner_pad * 2.0 - 4.0).max(t.control_height * 3.0));
            ui.push_id(("inspect", &row.name), |ui| {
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

                // Card header: subtle formula/error indicator (only when non-literal), bold name, star, close.
                let badge_info = expression_badge(row);
                let mut closed_now = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = t.space_6;
                    if let Some((badge, is_error)) = badge_info {
                        let glyph_color = if is_error { t.form_error } else { t.form_primary };
                        ui.add(egui::Label::new(egui::RichText::new(badge).monospace().strong().size(t.font_small).color(glyph_color)));
                    }
                    let title = if row.unnamed.is_some() { tr!("parameters.redesign.unnamed_driven") } else { row.name.as_str() };
                    let tip = format!("{title} · {}", kind_label(row));
                    let badge_reserve = if badge_info.is_some() { t.space_24 + t.space_4 } else { 0.0 };
                    let title_max = if dock == InspectorDock::Bottom {
                        (inner_w * 0.34).max(90.0)
                    } else {
                        (inner_w - t.control_height * 2.0 - t.space_16 - badge_reserve).max(64.0)
                    };
                    ui.allocate_ui_with_layout(egui::vec2(title_max, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(title).strong().monospace().size(t.font_label)).truncate())
                            .backing_on_hover_text(tip);
                    });
                    if dock == InspectorDock::Bottom {
                        let res_color = if has_error { t.form_error } else { t.form_ink };
                        ui.add(
                            egui::Label::new(egui::RichText::new(format!("= {result_text}")).monospace().strong().size(t.font_body).color(res_color))
                                .truncate(),
                        );
                        scrub(app, ui, d, row, 140.0);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = t.space_2;
                        let close = ui_kit::compact_button(ui, "×", tr!("ui.close"), true, false);
                        crate::scenario::publish_target("params:wb:close", close.rect);
                        if close.clicked() && flush_live_drafts(app, ui.ctx(), d, all) {
                            d.workbench.clear_tag_draft();
                            d.workbench.inspected = None;
                            d.redesign.selected.clear();
                            closed_now = true;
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
                    });
                });
                if closed_now {
                    return;
                }

                ui_kit::divider(ui, "inspector_head");
                let body_h = (size.y - outer_y - inner_pad * 2.0 - t.control_height - t.space_12).max(t.space_24);
                egui::ScrollArea::vertical()
                    .id_salt(("inspector_scroll", dock))
                    .max_width(inner_w)
                    .min_scrolled_height(0.0)
                    .max_height(body_h)
                    .auto_shrink([true, false])
                    .show(ui, |ui| {
                        ui.set_max_width(inner_w);
                        ui.spacing_mut().item_spacing.y = t.space_6;
                        // Expression + Result box + Literal numeric slider
                        expression_section(app, ui, d, row, dock, inner_w, &current_expr, &result_text, has_error);
                        // Clickable Dependencies & Used by pills (NO × delete buttons)
                        dependency_section(app, ui, d, row, all, &mut navigate_target, &mut select_feature_name);
                        // Global Tags editor (mutable chips with × + autocomplete)
                        tags_ui::inspector_section(app, ui, d, row);
                        // Multi-line framed Comment editor
                        comment_section(app, ui, d, row, inner_w);
                        // Collapsible Properties drawer (Qualified Path + Copy, Group, Unit, Source)
                        properties_section(app, ui, d, row);
                    });
            });
        })
    });
    crate::scenario::publish_rect("params:wb:inspector", card.inner.response.rect);

    if let Some(target) = navigate_target {
        if flush_live_drafts(app, ui.ctx(), d, all) {
            actions::navigate_to_parameter(d, all, &app.session.doc.components, &target);
        }
    } else if let Some(feature_name) = select_feature_name
        && let Some(id) = app.session.doc.features.iter().find(|f| f.name == feature_name).map(|f| f.id)
    {
        let _ = app.run("select.set", json!({"items": [{"type": "feature", "id": id}]}));
    }
}

/// Commit any uncommitted Inspector comment or live-mode expression draft for the currently
/// inspected parameter before hiding/closing the Inspector, navigating chips, or switching tabs.
/// Mirrors `redesign::finish_view_edit`: held-mode (`!parameters_apply_live`) expression drafts
/// stay held until Apply/OK, while invalid live expressions block the transition and show an error.
pub(in crate::params_dialog) fn flush_live_drafts(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog, all: &[Row]) -> bool {
    let Some(name) = d.workbench.inspected.clone() else { return true };
    let Some(row) = all.iter().find(|r| r.name == name) else { return true };
    if row.read_only {
        return true;
    }
    if let Some(comment) = d.comments.get(&name).cloned()
        && row.unnamed.is_none()
        && comment != row.comment
    {
        redesign::edit_cell(app, ctx, d, row, "inspector", COMMENT, comment);
        if d.error.is_some() {
            return false;
        }
    }
    if !app.preferences.parameters_apply_live {
        return true;
    }
    let Some(expr) = d.editing.get(&name).cloned() else { return true };
    if !is_text_param(row) && expr.trim().is_empty() {
        d.editing.remove(&name);
        d.error = None;
        return true;
    }
    if expr == row.expression {
        return true;
    }
    if let Err(error) = check_cached(app, d, &expr, &row.unit) {
        d.error = Some(error);
        return false;
    }
    redesign::edit_cell(app, ctx, d, row, "inspector", EXPRESSION, expr);
    d.error.is_none()
}

#[allow(clippy::too_many_arguments)]
fn expression_section(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    d: &mut ParamsDialog,
    row: &Row,
    dock: InspectorDock,
    inner_w: f32,
    current: &str,
    result_text: &str,
    has_error: bool,
) {
    let t = Tokens::get();
    let res_color = if has_error { t.form_error } else { t.form_ink };
    let section_font = ui_kit::type_face::semibold(t.font_small);

    if dock == InspectorDock::Bottom {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.expression")).font(section_font).color(t.form_dim)));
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
        ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.expression")).font(section_font.clone()).color(t.form_dim)));
        let mut expr_draft = current.to_owned();
        if row.read_only {
            framed_readout(ui, inner_w, &row.expression, t.form_ink, false);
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
        // Result row: label on left, framed read-only evaluated value box aligned to right edge.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_8;
            let label_w = 54.0;
            ui.allocate_ui_with_layout(egui::vec2(label_w, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(label_w);
                ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.result")).font(section_font).color(t.form_dim)));
            });
            let box_w = (inner_w - label_w - t.space_8).max(96.0);
            framed_readout(ui, box_w, result_text, res_color, has_error);
        });
        scrub(app, ui, d, row, inner_w);
    }
}

fn framed_readout(ui: &mut egui::Ui, width: f32, value: &str, ink: egui::Color32, error: bool) {
    let t = Tokens::get();
    let frame = egui::Frame::new()
        .fill(if error { t.form_error_fill } else { ui.visuals().extreme_bg_color })
        .stroke(egui::Stroke::new(1.0, if error { t.form_error } else { t.border }))
        .corner_radius(t.radius_sm)
        .inner_margin(egui::Margin::symmetric(t.space_8 as i8, t.space_4 as i8));
    ui.allocate_ui(egui::vec2(width, t.control_height), |ui| {
        frame.show(ui, |ui| {
            ui.set_min_width((width - t.space_16 - 2.0).max(40.0));
            ui.add(egui::Label::new(egui::RichText::new(value).monospace().strong().color(ink)).truncate()).backing_on_hover_text(value);
        });
    });
}

fn dependency_section(
    app: &SolveApp,
    ui: &mut egui::Ui,
    d: &ParamsDialog,
    row: &Row,
    all: &[Row],
    navigate_target: &mut Option<String>,
    select_feature_name: &mut Option<String>,
) {
    let t = Tokens::get();
    let section_font = ui_kit::type_face::semibold(t.font_small);
    let expression = d.editing.get(&row.name).unwrap_or(&row.expression);
    let uses = reads(&app.session.doc, row, expression);

    if uses.is_empty() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_8;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.dependencies")).font(section_font.clone()).color(t.form_dim)));
            ui.add(egui::Label::new(egui::RichText::new(tr!("None")).size(t.font_body).color(t.form_dim)));
        });
    } else {
        ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.dependencies")).font(section_font.clone()).color(t.form_dim)));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            ui.spacing_mut().item_spacing.y = t.space_4;
            for dep in &uses {
                let prefix = all.iter().find(|r| r.name == *dep).and_then(expression_badge).map(|(b, _)| b);
                let chip = nav_pill(ui, prefix, dep);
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
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.used_by")).font(section_font).color(t.form_dim)));
            ui.add(egui::Label::new(egui::RichText::new(tr!("None")).size(t.font_body).color(t.form_dim)));
        });
    } else {
        ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.used_by")).font(section_font).color(t.form_dim)));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            ui.spacing_mut().item_spacing.y = t.space_4;
            for reader in &row.readers {
                let (prefix, display) = match reader.strip_prefix("Feature:") {
                    Some(feature) => (Some("↗"), feature),
                    None => (all.iter().find(|r| r.name == *reader).and_then(expression_badge).map(|(b, _)| b), reader.as_str()),
                };
                let chip = nav_pill(ui, prefix, display);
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

/// Middle-ellipsize `text` so its single-line galley fits within `max_text_w`, preserving both
/// the leading prefix (`fx  horn.primary`) and the distinguishing leaf (`distance`).
fn ellipsize_middle_galley(painter: &egui::Painter, text: &str, font: egui::FontId, color: egui::Color32, max_text_w: f32) -> Arc<egui::Galley> {
    let full = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    if full.size().x <= max_text_w {
        return full;
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 6 {
        return full;
    }
    let mut lo = 2usize;
    let mut hi = chars.len() - 2;
    let mut best: Option<Arc<egui::Galley>> = None;
    while lo <= hi {
        let keep = (lo + hi) / 2;
        let left_n = (keep + 1) / 2;
        let right_n = keep / 2;
        let candidate: String = chars[..left_n].iter().chain(std::iter::once(&'…')).chain(chars[chars.len() - right_n..].iter()).collect();
        let g = painter.layout_no_wrap(candidate, font.clone(), color);
        if g.size().x <= max_text_w {
            best = Some(g);
            lo = keep + 1;
        } else if keep == 0 {
            break;
        } else {
            hi = keep - 1;
        }
    }
    best.unwrap_or(full)
}

/// Clickable read-only navigation pill (`servo.width` or `fx  span`) with NO `×` delete button.
fn nav_pill(ui: &mut egui::Ui, prefix: Option<&str>, name: &str) -> egui::Response {
    let t = Tokens::get();
    let text = match prefix {
        Some(p) => format!("{p}  {name}"),
        None => name.to_owned(),
    };
    let font = egui::FontId::monospace(t.font_body);
    let pad_x = t.space_8;
    let max_pill_w = ui.available_width().max(64.0);
    let max_text_w = (max_pill_w - pad_x * 2.0).max(28.0);
    let galley = ellipsize_middle_galley(ui.painter(), &text, font, t.form_ink, max_text_w);
    let h = (t.font_body + t.space_10).max(22.0);
    let w = (galley.size().x + pad_x * 2.0).min(max_pill_w);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let radius = (h * 0.5).round() as u8;
        let fill = if response.hovered() { t.selected_bg } else { t.panel };
        let stroke = if response.hovered() { t.form_primary } else { t.border };
        ui.painter().rect_filled(rect, radius, fill);
        ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
        let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
        let top = ((rect.center().y - galley.size().y * 0.5 - rise) * ppp).round() / ppp;
        let left = rect.left() + pad_x;
        ui.painter().with_clip_rect(ui.clip_rect().intersect(rect.shrink2(egui::vec2(t.space_4, 0.0)))).galley(
            egui::pos2(left, top),
            galley,
            t.form_ink,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(name)
}

fn comment_section(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, row: &Row, inner_w: f32) {
    let t = Tokens::get();
    ui.add(egui::Label::new(egui::RichText::new(tr!("Comment")).font(ui_kit::type_face::semibold(t.font_small)).color(t.form_dim)));
    if row.read_only || row.unnamed.is_some() {
        let shown = if row.comment.is_empty() { "—" } else { row.comment.as_str() };
        framed_readout(ui, inner_w, shown, t.form_dim, false);
    } else {
        let mut comment = d.comments.get(&row.name).unwrap_or(&row.comment).clone();
        let id = ui.make_persistent_id(("note", &row.name));
        let (field, plain_enter_commit) = ui_kit::framed_comment_editor(ui, id, &mut comment, tr!("Comment"), inner_w, 2);
        crate::scenario::publish_target("params:wb:comment", field.rect);
        if field.changed() {
            d.comments.insert(row.name.clone(), comment.clone());
        }
        let enter_commit = if plain_enter_commit {
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            true
        } else {
            enter_for(ui, field.has_focus() || field.lost_focus())
        };
        if (field.lost_focus() || enter_commit) && comment != row.comment {
            redesign::edit_cell(app, ui.ctx(), d, row, "inspector", COMMENT, comment);
        }
        if enter_commit {
            field.surrender_focus();
        }
    }
}

fn properties_section(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, row: &Row) {
    let t = Tokens::get();
    ui.add_space(t.space_2);
    let label = tr!("parameters.inspector.properties");
    let galley = ui.painter().layout_no_wrap(label.to_owned(), ui_kit::type_face::semibold(t.font_small), t.form_dim);
    let toggle_w = (t.form_section_icon_size + t.space_6 + galley.size().x + t.space_8).min(ui.available_width().max(80.0));
    let (toggle_rect, _) = ui.allocate_exact_size(egui::vec2(toggle_w, t.control_height), egui::Sense::hover());
    let toggle = ui
        .interact(toggle_rect, ui.make_persistent_id(("inspector_props_toggle", &row.name)), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(toggle_rect) {
        if toggle.hovered() {
            ui.painter().rect_filled(toggle_rect, t.control_radius, t.hover);
        }
        let ink = if toggle.hovered() || toggle.has_focus() { t.form_ink } else { t.form_dim };
        let icon_center = egui::pos2(toggle_rect.left() + t.form_section_icon_size * 0.5 + t.space_2, toggle_rect.center().y);
        ui_kit::disclosure(ui.painter(), icon_center, d.workbench.properties_open, ink);
        let text_galley = ui.painter().layout_no_wrap(label.to_owned(), ui_kit::type_face::semibold(t.font_small), ink);
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let rise = egui::galley_cap_ink_rise(ui.painter(), &text_galley);
        let y = ((toggle_rect.center().y - text_galley.size().y * 0.5 - rise) * ppp).round() / ppp;
        ui.painter().galley(egui::pos2(toggle_rect.left() + t.form_section_icon_size + t.space_6, y), text_galley, ink);
    }
    toggle.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, true, d.workbench.properties_open, label));
    ui.ctx().accesskit_node_builder(toggle.id, |node| node.set_expanded(d.workbench.properties_open));
    crate::scenario::publish_target("params:wb:properties_toggle", toggle.rect);
    let mut just_opened = false;
    if toggle.clicked() {
        d.workbench.properties_open = !d.workbench.properties_open;
        just_opened = d.workbench.properties_open;
    }
    if !d.workbench.properties_open {
        return;
    }
    let body = ui.indent("inspector_properties_body", |ui| {
        ui.spacing_mut().item_spacing.y = t.space_4;
        // Qualified Path + 1-click Copy button
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.path")).color(t.form_dim)));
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
            ui.add(egui::Label::new(egui::RichText::new(&row.name).monospace()).truncate()).backing_on_hover_text(&row.name);
        });
        // Group / Namespace path
        let group_label = row
            .user_group
            .and_then(|id| d.group_paths.get(&id).map(String::as_str))
            .unwrap_or_else(|| if row.group.is_empty() { tr!("parameters.sheet.ungrouped") } else { row.group.as_str() });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.group")).color(t.form_dim)));
            ui.add(egui::Label::new(egui::RichText::new(group_label).monospace()).truncate());
        });
        // Unit & Source / Kind (ensures unit stays editable/visible in Inspector on narrow layouts)
        if row.source == "user" && !row.read_only {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = t.space_6;
                ui.add(egui::Label::new(egui::RichText::new(solidcraft_ui_text::tr_label("Unit")).color(t.form_dim)));
                let units: Vec<_> = UNITS.iter().map(|u| unit_label(u)).collect();
                let mut selected = UNITS.iter().position(|u| *u == row.unit).unwrap_or(0);
                let before = selected;
                let _ = ui_kit::dropdown(ui, &format!("inspector_unit:{}", row.name), &mut selected, &units);
                if selected != before
                    && let Some(&next_unit) = UNITS.get(selected)
                {
                    redesign::edit_cell(app, ui.ctx(), d, row, "inspector", UNIT, unit_label(next_unit).to_owned());
                }
            });
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.source")).color(t.form_dim)));
            ui.add(egui::Label::new(egui::RichText::new(format!("{} · {}", kind_label(row), row.source)).color(t.form_ink)).truncate());
        });
    });
    if just_opened {
        ui.scroll_to_rect(body.response.rect, Some(egui::Align::BOTTOM));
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
