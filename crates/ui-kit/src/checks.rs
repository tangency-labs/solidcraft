//! The only checkbox box and check glyph, shared by inline, palette, grid and menu rows.
use crate::BackingTooltipExt as _;
use egui::{Rect, Response, Ui, pos2, vec2};
use solidcraft_theme::Tokens;

/// Fixed logical size and pixel-aligned origin, independent of a caller's fonts or spacing.
pub(super) fn box_at(ui: &Ui, center: egui::Pos2) -> Rect {
    let t = Tokens::get();
    let ppp = ui.ctx().pixels_per_point();
    let min = center - vec2(t.space_14, t.space_14) / 2.0;
    Rect::from_min_size(pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp), vec2(t.space_14, t.space_14))
}

/// One path for every tick, including menu rows. Mixed state uses a horizontal bar.
pub(super) fn paint_check_glyph(painter: &egui::Painter, square: Rect, mixed: bool, ink: egui::Color32) {
    let t = Tokens::get();
    let mark = square.shrink(t.space_3);
    let points = if mixed { vec![mark.left_center(), mark.right_center()] } else { vec![mark.left_center(), mark.center_bottom(), mark.right_top()] };
    painter.add(egui::Shape::line(points, egui::Stroke::new(t.space_2, ink)));
}

/// All states use the same geometry. Disabled opacity is inherited from egui's disabled UI.
pub(super) fn paint_box(ui: &Ui, square: Rect, response: &Response, on: bool, mixed: bool) {
    let t = Tokens::get();
    let selected = on || mixed;
    let border = if selected || response.hovered() || response.has_focus() { t.form_primary } else { t.control_border };
    let fill = if t.borders.bevel.is_some() {
        t.input_fill()
    } else if selected {
        t.form_primary_fill
    } else if response.hovered() {
        t.hover
    } else {
        t.control_fill
    };
    ui.painter().rect(
        square,
        t.radius_sm,
        fill,
        if selected || response.hovered() || response.has_focus() { egui::Stroke::new(1.0, border) } else { t.control_border_stroke(border) },
        egui::StrokeKind::Inside,
    );
    if let Some(bevel) = t.borders.bevel {
        bevel.paint(ui.painter(), square, t.radius_sm, true, response.enabled());
    }
    if selected {
        paint_check_glyph(ui.painter(), square, mixed, if t.borders.bevel.is_some() { t.form_ink } else { t.on_accent });
    }
    if response.has_focus() {
        ui.painter().rect_stroke(square.expand(t.space_2), t.radius_sm, egui::Stroke::new(1.0, t.form_primary), egui::StrokeKind::Outside);
    }
}

/// Checkboxes only via crate::checkbox. Labels, accessibility, keyboard and response stay native.
pub fn checkbox(ui: &mut Ui, label: &str, value: &mut bool) -> Response {
    checkbox_indeterminate(ui, label, value, false)
}

/// A radio button of one `choice` among others for `value`: clicking it makes `value` that choice.
/// Tokens: as [`checkbox`].
pub fn radio<T: Copy + PartialEq>(ui: &mut Ui, label: &str, value: &mut T, choice: T) -> Response {
    super::settings_search::note_unlabelled(ui, &[label]);
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_label);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, t.form_ink);
    let size = galley.size();
    let diameter = t.space_14;
    let gap = t.space_6;
    let width = (diameter + gap + size.x).max(ui.spacing().interact_size.y).min(super::metrics::dimension(ui.available_width()));
    let height = ui.spacing().interact_size.y.max(diameter).max(size.y);
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    if response.clicked() && *value != choice {
        *value = choice;
        response.mark_changed();
    }
    let center = rect.left_center() + vec2(diameter / 2.0, 0.0);
    let circle = egui::Rect::from_center_size(center, vec2(diameter, diameter));
    let selected = *value == choice;
    let border = if selected || response.hovered() || response.has_focus() { t.form_primary } else { t.control_border };
    ui.painter().circle(
        circle.center(),
        diameter / 2.0,
        if selected {
            t.form_primary_fill
        } else if response.hovered() {
            t.hover
        } else {
            t.control_fill
        },
        egui::Stroke::new(1.0, border),
    );
    if selected {
        ui.painter().circle_filled(circle.center(), diameter * 0.25, t.form_primary);
    }
    if response.has_focus() {
        ui.painter().circle_stroke(circle.center(), diameter / 2.0 + t.space_2, egui::Stroke::new(1.0, t.form_primary));
    }
    ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).galley(
        pos2(circle.right() + gap, rect.center().y - size.y / 2.0),
        galley,
        t.form_ink,
    );
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, label));
    super::layout::publish_geometry(ui, &response);
    response
}

/// A checkbox with a command's icon between the box and the label (Customize Toolbar, #11471).
/// The icon is part of the target. Tokens: as [`checkbox`], plus space_16 for the icon.
pub fn checkbox_icon(ui: &mut Ui, label: &str, icon: &str, value: &mut bool) -> Response {
    check_row(ui, label, icon, value, false)
}

/// Mixed values become checked when activated; the caller owns whether selection is mixed.
/// Tokens: space_14/3/2/6, radius_sm, control_fill/border, form_primary/ink, hover, on_accent.
pub fn checkbox_indeterminate(ui: &mut Ui, label: &str, value: &mut bool, mixed: bool) -> Response {
    check_row(ui, label, "", value, mixed)
}

/// The box, then `icon` when it is not empty, then the label.
fn check_row(ui: &mut Ui, label: &str, icon: &str, value: &mut bool, mixed: bool) -> Response {
    super::settings_search::note_unlabelled(ui, &[label]);
    if super::settings_search::querying(ui) && !super::settings_search::visible(ui, &[label]) {
        return super::settings_search::hidden_response(ui);
    }
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_label);
    let gap = if label.is_empty() { 0.0 } else { t.space_6 };
    let icon_width = if icon.is_empty() { 0.0 } else { t.space_6 + t.space_16 };
    let wrap = ui.style().wrap_mode == Some(egui::TextWrapMode::Wrap);
    let galley = if wrap {
        ui.painter().layout(label.to_owned(), font.clone(), t.form_ink, (ui.available_width() - t.space_14 - icon_width - gap).max(0.0))
    } else {
        ui.painter().layout_no_wrap(label.to_owned(), font.clone(), t.form_ink)
    };
    let width =
        (t.space_14 + icon_width + gap + galley.size().x).max(ui.spacing().interact_size.y).min(super::metrics::dimension(ui.available_width()));
    let height = ui.spacing().interact_size.y.max(t.space_14).max(galley.size().y).max(if icon.is_empty() { 0.0 } else { t.space_16 });
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    super::settings_search::remember(ui, label, rect);
    super::settings_search::follow(ui, label, rect);
    if response.clicked() {
        *value = mixed || !*value;
        response.mark_changed();
    }
    let square = box_at(ui, pos2(rect.left() + t.space_14 / 2.0, rect.center().y));
    paint_box(ui, square, &response, *value, mixed && !response.changed());
    if !icon.is_empty() {
        let at = Rect::from_center_size(pos2(square.right() + t.space_6 + t.space_16 / 2.0, rect.center().y), vec2(t.space_16, t.space_16));
        super::icons::paint_icon(&ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)), at, icon, 1.0);
    }
    // The box is snapped to a device pixel, which can leave the text less room than its width by a
    // fraction of one: a pixel of slack keeps an exactly-sized label from eliding ("Fl…").
    let text_rect = Rect::from_min_max(pos2((square.right() + icon_width + gap).min(rect.right()), rect.top()), rect.max + vec2(1.0, 0.0));
    if wrap {
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let at = pos2((text_rect.left() * ppp).round() / ppp, ((text_rect.center().y - galley.size().y / 2.0) * ppp).round() / ppp);
        ui.painter().with_clip_rect(ui.clip_rect().intersect(text_rect)).galley(at, galley, t.form_ink);
    } else {
        super::text::paint_text(ui, text_rect, label, font, t.form_ink, false);
    }
    response.widget_info(|| {
        let accessible = if label.is_empty() { solidcraft_ui_text::tr_label(super::row_label(ui)) } else { label };
        let mut info = egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *value, accessible);
        if mixed && !response.changed() {
            info.selected = None;
        }
        info
    });
    super::layout::publish_geometry(ui, &response);
    response
}

#[cfg(test)]
#[path = "checks_tests.rs"]
pub(super) mod tests;

/// The size of [`switch_at`]'s pill.
pub fn switch_size() -> egui::Vec2 {
    let t = Tokens::get();
    vec2(t.space_24 + t.space_8, t.space_16 + t.space_2)
}

/// A slide switch (a knob in a pill) at an explicit rect, for a settings card's on/off.
pub fn switch_at(ui: &mut Ui, rect: Rect, label: &str, value: &mut bool) -> Response {
    let t = Tokens::get();
    let mut response = ui.interact(rect, ui.make_persistent_id(("switch", label)), egui::Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let on = *value;
    let fill = if on {
        t.form_primary_fill
    } else if response.hovered() {
        t.form_dim
    } else {
        t.control_border
    };
    ui.painter().rect_filled(rect, rect.height() / 2.0, fill);
    let knob = rect.height() / 2.0 - t.space_2;
    let x = if on { rect.right() - t.space_2 - knob } else { rect.left() + t.space_2 + knob };
    ui.painter().circle_filled(pos2(x, rect.center().y), knob, if on { t.on_accent } else { t.form_ink });
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(t.space_2),
            rect.height() / 2.0 + t.space_2,
            egui::Stroke::new(t.space_2, t.form_primary),
            egui::StrokeKind::Outside,
        );
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, label));
    response.backing_on_hover_text(label)
}

/// A checkbox at an explicit square, for vertically centred settings-card actions.
pub fn checkbox_at(ui: &mut Ui, rect: Rect, label: &str, value: &mut bool) -> Response {
    let mut response = ui.interact(rect, ui.make_persistent_id(("checkbox", label)), egui::Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    paint_box(ui, rect, &response, *value, false);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *value, label));
    response.backing_on_hover_text(label)
}
