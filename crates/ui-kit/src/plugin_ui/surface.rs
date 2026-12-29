//! A positioned region in a plugin panel. The host supplies a checked rectangle
//! and semantic content. All interaction, typography and artwork belong to the kit.
use crate::BackingTooltipExt as _;
use egui::{FontId, Id, Rect, Response, Sense, Ui, WidgetInfo, pos2, vec2};
use solidcraft_theme::{TabAccent, Tokens};

/// The data is borrowed from the currently displayed view. There are no guest paint callbacks.
pub struct Region<'a> {
    pub label: &'a str,
    pub icon: &'a str,
    pub picture: Option<egui::load::SizedTexture>,
    pub tip: &'a str,
    pub style: &'a str,
    pub interactive: bool,
    pub draggable: bool,
    pub joined_left: bool,
    pub joined_right: bool,
    pub disabled: bool,
}

/// Draw a single line of text, an icon, a divider or a focusable action within the supplied box.
pub fn region(ui: &mut Ui, rect: Rect, id: Id, region: Region<'_>) -> Response {
    let Region { label, icon, picture, tip, style, interactive, draggable, disabled, joined_left, joined_right } = region;
    let t = Tokens::get();
    let enabled = ui.is_enabled() && !disabled;
    let interactive = interactive || draggable;
    let clickable = enabled && interactive;
    let sense = if !clickable {
        Sense::hover()
    } else if draggable {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let response = ui.interact(rect, id, sense);
    let accent = TabAccent::current(ui.ctx());
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let selected = matches!(style, "selected" | "tab");
    let hovered = response.hovered() && clickable;
    if style == "line" {
        painter.rect_filled(rect, 0, t.border);
        return response;
    }
    let left = if joined_left { 0 } else { t.control_radius };
    let right = if joined_right { 0 } else { t.control_radius };
    let radius = egui::CornerRadius { nw: left, sw: left, ne: right, se: right };
    let segmented_primary = style == "primary" && (joined_left || joined_right);
    if style == "selected" {
        painter.rect_filled(rect, radius, accent.soft);
        painter.rect_filled(Rect::from_min_size(rect.min, vec2(t.space_2, rect.height())), 0, accent.color);
    } else if style == "primary" && (enabled || segmented_primary) {
        painter.rect_filled(rect, radius, t.form_primary_fill);
        if hovered {
            painter.rect_filled(rect, radius, t.on_accent.gamma_multiply(0.12));
        }
    } else if hovered || style == "button" {
        painter.rect_filled(rect, radius, if hovered { t.hover } else { t.control_fill });
    }
    if joined_left {
        let divider = if segmented_primary { t.on_accent.gamma_multiply(0.32) } else { t.border };
        painter.rect_filled(Rect::from_min_size(rect.min, vec2(1.0, rect.height())), 0, divider);
    }
    if style == "tab" {
        painter.rect_filled(Rect::from_min_size(rect.left_bottom() - vec2(0.0, t.space_2), vec2(rect.width(), t.space_2)), 0, accent.color);
    }
    if response.has_focus() && clickable {
        painter.rect_stroke(rect, radius, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
    let ink = if !enabled && segmented_primary {
        t.on_accent.gamma_multiply(0.45)
    } else if !enabled {
        t.form_dim
    } else {
        match style {
            "muted" => t.text_dim,
            "accent" => accent.ink,
            "primary" => t.on_accent,
            _ => t.form_ink,
        }
    };
    let mut text_rect = rect.shrink2(vec2(t.space_6, 0.0));
    if let Some(photo) = picture {
        let scale = (rect.width() / photo.size.x).min(rect.height() / photo.size.y);
        let dst = Rect::from_center_size(rect.center(), photo.size * scale);
        painter.image(photo.id, dst, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
    }
    if !icon.is_empty() {
        let size = rect.height().min(rect.width()).min(t.form_icon_size);
        let center = if label.is_empty() { rect.center() } else { pos2(text_rect.left() + size / 2.0, rect.center().y) };
        let area = Rect::from_center_size(center, vec2(size, size));
        if style == "primary" || style == "accent" {
            crate::icons::paint_ink(&painter, area, icon, ink);
        } else {
            crate::icons::paint_icon(&painter, area, icon, if enabled { 1.0 } else { 0.45 });
        }
        text_rect.min.x = area.right() + t.space_6;
    }
    if !label.is_empty() && text_rect.is_positive() {
        let font = match style {
            "heading" => crate::type_face::semibold(t.font_body),
            "selected" | "tab" | "primary" => crate::type_face::semibold(t.font_label),
            "muted" => FontId::proportional(t.font_small),
            _ => FontId::proportional(t.font_label),
        };
        if icon.is_empty() && matches!(style, "button" | "primary") {
            let width = painter.layout_no_wrap(label.to_owned(), font.clone(), ink).size().x;
            text_rect.min.x += ((text_rect.width() - width) / 2.0).max(0.0);
        }
        crate::paint_text(ui, text_rect, label, font, ink, false);
    }
    let name = if label.is_empty() { tip } else { label };
    response.widget_info(|| {
        if interactive {
            WidgetInfo::selected(egui::Role::Button, enabled, selected, name)
        } else {
            WidgetInfo::labeled(egui::Role::Label, enabled, name)
        }
    });
    if response.clicked() && clickable {
        response.request_focus();
    }
    let response = if clickable { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response };
    if tip.is_empty() { response } else { response.backing_on_hover_text(tip) }
}
