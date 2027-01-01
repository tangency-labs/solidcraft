//! Selectable resources with optional images, contextual help and deletion.
use super::CatalogItem;
use crate::ui_kit::{self as kit, BackingTooltipExt as _};
use egui::{Color32, vec2};
use solidcraft_theme::Tokens;

pub(crate) fn register_image(ctx: &egui::Context, key: &str, texture: egui::TextureId) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("tool_form_asset", key)), texture));
}
/// `text` on one line, ending in … when it is wider than `width`.
pub(crate) fn fitted(ui: &egui::Ui, text: &str, width: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), egui::FontId::proportional(Tokens::get().font_button), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// An icon, or the first letter of the name on a tile when there is none.
fn paint_icon(ui: &egui::Ui, rect: egui::Rect, tex: Option<egui::TextureId>, name: &str) {
    match tex {
        Some(id) => {
            egui::Image::new((id, rect.size())).paint_at(ui, rect);
        }
        None => {
            let t = Tokens::get();
            ui.painter().rect_filled(rect, t.radius_sm.saturating_sub(1), t.chip);
            let letter = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            crate::ui_kit::paint_anchored(
                ui.painter(),
                rect.center(),
                egui::Align2::CENTER_CENTER,
                letter,
                egui::FontId::proportional(solidcraft_theme::Tokens::get().font_small),
                t.text,
            );
        }
    }
}

fn image(ui: &egui::Ui, rect: egui::Rect, item: &CatalogItem) {
    if let Some(key) = &item.image {
        let texture = ui.ctx().data(|d| d.get_temp::<egui::TextureId>(egui::Id::unique(("tool_form_asset", key))));
        paint_icon(ui, rect, texture, &item.label);
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    current: &str,
    placeholder: &str,
    items: &[CatalogItem],
    intent: (&mut Option<String>, &mut Option<String>, &mut bool),
) -> egui::Rect {
    let (selected, removed, opened) = intent;
    let active = items.iter().find(|item| item.key == current);
    let shown = match active {
        Some(item) if item.image.is_some() => std::borrow::Cow::Owned(format!("  {}", item.label)),
        Some(item) => std::borrow::Cow::Borrowed(item.label.as_str()),
        None => std::borrow::Cow::Borrowed(placeholder),
    };
    let t = Tokens::get();
    let side = t.space_16;
    let mut draw = |ui: &mut egui::Ui| {
        let response = kit::dropdown_menu(ui, id, &shown, |ui| {
            *opened = true;
            for item in items {
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height), egui::Sense::click());
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), current == item.key, &item.label));
                // The combo owns scrolling. Reserve every row for its scroll range, and only
                // lay out text, resolve textures and publish hit targets for displayed rows.
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                if response.hovered() || current == item.key {
                    ui.painter().rect_filled(rect, t.radius_sm, if response.hovered() { t.hover } else { t.selected_bg });
                }
                let thumbnail = egui::Rect::from_center_size(rect.left_center() + vec2(side / 2.0 + t.space_4, 0.0), vec2(side, side));
                image(ui, thumbnail, item);
                let left = thumbnail.right() + t.space_6;
                let text = fitted(ui, &item.label, rect.right() - left - t.space_6, t.text);
                let rise = egui::galley_cap_ink_rise(ui.painter(), &text);
                ui.painter().galley(egui::pos2(left, rect.center().y - text.size().y / 2.0 - rise), text, t.text);
                crate::scenario::publish_target(&item.target, rect);
                crate::scenario::publish_target(&format!("dialog:list:{}", item.key), rect);
                if item.removable && response.hovered() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)) {
                    *removed = Some(item.key.clone());
                }
                if response.clicked() {
                    *selected = Some(item.key.clone());
                    ui.close();
                }
                response.backing_on_hover_text(if item.tip.is_empty() { &item.label } else { &item.tip });
            }
        });
        let rect = response.rect;
        if let Some(item) = active {
            let at =
                egui::Rect::from_min_size(response.rect.left_center() + vec2(ui.spacing().button_padding.x + 1.0, -side / 2.0), vec2(side, side));
            image(ui, at, item);
            response.backing_on_hover_text(&item.label);
        }
        rect
    };
    if label.is_empty() { draw(ui) } else { kit::row(ui, label, draw) }
}

/// `chosen` and `activated`: the row clicked, and whether by a double-click. The list is as
/// tall as its rows, up to `visible_rows`, and scrolls past that.
pub(super) fn list(
    ui: &mut egui::Ui,
    id: &str,
    items: &[CatalogItem],
    selected: Option<&str>,
    (chosen, activated): (&mut Option<String>, &mut bool),
    visible_rows: usize,
) {
    let height = kit::row_height();
    kit::list_frame(ui, id, |ui| {
        // The gaps between the rows count too, else the last ones are out of sight.
        let (rows, gap) = (visible_rows.clamp(1, 24) as f32, ui.spacing().item_spacing.y);
        egui::ScrollArea::vertical().id_salt(id).max_height((height + gap) * rows - gap).show_rows(ui, height, items.len(), |ui, range| {
            for index in range {
                let Some(item) = items.get(index) else { continue };
                ui.horizontal(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    if let Some([r, g, b]) = item.color {
                        kit::color_thumbnail(ui, ui.scope_id().with((&item.key, "sample")), Color32::from_rgb(r, g, b), &item.label, ());
                    }
                    let button = kit::list_picker(ui, &item.key, &item.label, selected == Some(item.key.as_str())).backing_on_hover_text(&item.tip);
                    crate::scenario::publish_target(&item.target, button.rect);
                    if button.clicked() {
                        *chosen = Some(item.key.clone());
                        *activated = button.double_clicked();
                    }
                });
            }
        });
    });
}
