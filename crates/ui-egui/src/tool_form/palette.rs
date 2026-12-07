//! Frequently used illustrated choices and a grouped menu for the rest.
use super::PaletteItem;
use crate::ui_kit::{self as kit, BackingTooltipExt as _, Button, Container, Surface};
use egui::{Align, FontId, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;

fn choice(ui: &mut Ui, t: &Tokens, rect: Rect, info: &PaletteItem, on: bool) -> egui::Response {
    let mut cell = ui.new_child(UiBuilder::new().id_salt(info.key).max_rect(rect));
    let response = kit::button_at(&mut cell, info.key, rect, "", if on { Button::SmallSelected } else { Button::Normal });
    solidcraft_ui_registry::publish_target(info.key, rect);
    let icon = Rect::from_center_size(pos2(rect.center().x, rect.top() + t.space_8 + t.space_24 / 2.0), vec2(t.space_24, t.space_24));
    kit::icons::paint_icon(ui.painter(), icon, info.icon, 1.0);
    // The icon and the two text lines have separate slots: wrapping never raises text over the icon.
    let slot = Rect::from_min_max(pos2(rect.left() + t.space_4, icon.bottom() + t.space_2), rect.max - vec2(t.space_4, t.space_2));
    let font = if on { kit::type_face::semibold(t.font_body) } else { FontId::proportional(t.font_body) };
    let mut job = egui::text::LayoutJob::single_section(
        info.label.into(),
        egui::TextFormat { font_id: font, color: t.form_ink, line_height: Some(t.space_14), ..Default::default() },
    );
    job.wrap.max_width = slot.width();
    job.wrap.max_rows = 2;
    job.halign = Align::Center;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    // Centre-aligned galleys are anchored on x=0, rather than their left edge.
    let at = pos2(slot.center().x, slot.top());
    #[cfg(test)]
    {
        solidcraft_ui_registry::publish_rect(&format!("{}:icon", info.key), icon);
        solidcraft_ui_registry::publish_rect(&format!("{}:label", info.key), galley.rect.translate(at.to_vec2()));
        solidcraft_ui_registry::publish_count(&format!("{}:lines", info.key), galley.rows.len() as f64);
    }
    ui.painter().with_clip_rect(slot.intersect(ui.clip_rect())).galley(at, galley, t.form_ink);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, info.label));
    response.backing_on_hover_text(info.label)
}

fn dashed_outline(ui: &Ui, rect: Rect, t: &Tokens) {
    // add_choice is square and paints a plus. Reuse the kit's dash helper for this wide caption button.
    let stroke = t.control_border_stroke(t.control_border);
    let mut perimeter = Vec::new();
    egui::epaint::tessellator::path::rounded_rectangle(
        &mut perimeter,
        egui::epaint::RoundedRect::new(rect.shrink(stroke.width / 2.0), f32::from(t.control_radius)),
    );
    if let Some(first) = perimeter.first().copied() {
        perimeter.push(first);
    }
    ui.painter().extend(kit::dashed_line(&perimeter, ui.clip_rect(), stroke, t.space_3, t.space_3));
}

fn more_button(ui: &mut Ui, rect: Rect, t: &Tokens) -> egui::Response {
    let mut control = ui.new_child(UiBuilder::new().id_salt("more").max_rect(rect));
    // The kit's styled Ghost still supplies an explicit stroke to egui. Its plain text action
    // has no frame override, so the shared dash helper is the only border painted here.
    let response = control.with_layout(Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| kit::text_button(ui, "", true)).inner;
    dashed_outline(ui, rect, t);
    response
}

pub(super) fn show(
    ui: &mut Ui,
    id: &str,
    items: &[PaletteItem],
    current: &str,
    more: &str,
    hint: &str,
    open: &mut bool,
    chosen: &mut Option<String>,
) {
    let t = Tokens::get();
    let featured: Vec<_> = items.iter().filter(|item| item.featured).collect();
    for row in featured.chunks(4) {
        let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height * 2.0 + t.space_10), Sense::hover());
        let width = ((band.width() - t.space_6 * (row.len().saturating_sub(1)) as f32) / row.len() as f32).max(0.0);
        for (index, item) in row.iter().enumerate() {
            let rect = Rect::from_min_size(band.min + vec2(index as f32 * (width + t.space_6), 0.0), vec2(width, band.height()));
            if choice(ui, &t, rect, item, current == item.key).clicked() {
                *chosen = Some(item.key.into());
            }
        }
    }
    let Some(active) = items.iter().find(|item| item.key == current).or_else(|| items.first()) else {
        return;
    };
    if items.iter().all(|item| item.featured) {
        return;
    }
    let height = if active.featured { t.control_height + t.space_2 } else { t.control_height + t.space_8 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let response = more_button(ui, rect, &t);
    let caption = if active.featured { more.into() } else { format!("{}   {more}", active.label) };
    let arrow = t.space_14;
    let galley = ui.painter().layout_no_wrap(caption, FontId::proportional(t.font_label), t.form_ink);
    let start = rect.center().x - (galley.size().x + t.space_6 + arrow) / 2.0;
    let indicator = Rect::from_center_size(pos2(start + galley.size().x + t.space_6 + arrow / 2.0, rect.center().y), vec2(arrow, arrow));
    ui.painter().galley(pos2(start, rect.center().y - galley.size().y / 2.0), galley, t.form_ink);
    kit::dropdown_indicator(ui.painter(), indicator, t.form_dim);
    solidcraft_ui_registry::publish_target(&format!("{id}:more"), rect);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), more));
    if response.clicked() {
        *open = !*open;
    }
    Container::new(ui.ctx(), Surface::Popup).menu(&response).open_bool(open).width(rect.width()).show(|ui| {
        egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() - 2.0 * t.space_24).show(ui, |ui| {
            let mut groups = Vec::new();
            for item in items.iter().filter(|item| !item.featured) {
                if !groups.contains(&item.group) {
                    groups.push(item.group);
                }
            }
            for group in groups {
                kit::section_heading(ui, group);
                for item in items.iter().filter(|item| !item.featured && item.group == group) {
                    let caption = item.badge.map_or_else(|| item.label.to_owned(), |badge| format!("{} · {badge}", item.label));
                    if kit::icon_label_button(ui, &caption, item.icon, true, false).clicked() {
                        *chosen = Some(item.key.into());
                        ui.close();
                    }
                }
            }
            kit::text(ui, hint, kit::Text::Note(id));
        });
    });
}
