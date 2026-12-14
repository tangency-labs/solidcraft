//! Shared touch controls and inline card composition. Hosts own placement, scrolling and commands.
use crate::{BackingTooltipExt as _, CardSurface, Container, Item, MenuItem, Surface};
use egui::{FontId, Id, InnerResponse, Rect, Response, Sense, Ui, pos2, vec2};
use solidcraft_theme::Tokens;
use std::sync::Arc;

/// Apply the tablet component metrics to the existing shared form builders. The guard restores
/// the enclosing host, including when a gallery embeds the controls in a desktop window.
/// Tokens: `space_24/16/12/10/8/4, control_height, control_radius, form_button_height, form_footer_height, radius_sm/md/lg/xl`.
pub fn host_style(ctx: &egui::Context, enabled: bool) -> impl Drop + use<> {
    struct Restore<T> {
        ctx: egui::Context,
        previous: bool,
        _tokens: T,
    }
    impl<T> Drop for Restore<T> {
        fn drop(&mut self) {
            self.ctx.data_mut(|d| d.insert_temp(Id::unique("sc_touch_components"), self.previous));
        }
    }
    let previous = active(ctx);
    ctx.data_mut(|d| d.insert_temp(Id::unique("sc_touch_components"), enabled));
    fn metrics(t: &mut Tokens) {
        t.control_height = t.space_24 * 2.0;
        t.form_button_height = t.control_height;
        // The shared footer reserves ten points above and below its actions.
        t.form_footer_height = t.form_button_height + t.space_10 * 2.0;
        t.control_radius = t.space_12 as u8;
        t.radius_sm = t.space_8 as u8;
        t.radius_md = t.space_8 as u8;
        t.radius_lg = (t.space_24 - t.space_4) as u8;
        t.radius_xl = t.radius_lg;
    }
    Restore { ctx: ctx.clone(), previous, _tokens: solidcraft_theme::scoped_control_metrics(enabled.then_some(metrics)) }
}

pub(crate) fn active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::unique("sc_touch_components"))).unwrap_or(false)
}

/// Shared card for sheets, tool options, search and panels: radius 20, inset 8.
/// Tokens: `space_24/8/4, dialog_body`; uses the normal container backing/shadow policy.
pub fn card_frame(ctx: &egui::Context) -> egui::Frame {
    let t = Tokens::get();
    Container::floating_card(Surface::Window)
        .frame(ctx, t.dialog_body, crate::frame::Side::Right)
        .corner_radius((t.space_24 - t.space_4) as u8)
        .inner_margin(t.space_8)
        .stroke(egui::Stroke::NONE)
}

/// The same glass backing for document, history and selection bars; radius 16, inset 4.
/// Tokens: [`card_frame`], `space_16/4`.
pub fn bar_frame(ctx: &egui::Context) -> egui::Frame {
    let t = Tokens::get();
    card_frame(ctx).corner_radius(t.space_16 as u8).inner_margin(t.space_4)
}

/// A card's content builder. All cards use this same composition, regardless of their panel.
/// Tokens: [`card_frame`].
pub fn card<R>(ui: &mut Ui, id: Id, body: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    ui.push_id(id, |ui| Container::show_backing(ui, card_frame(ui.ctx()), body)).inner
}

/// Three action hierarchies shared by every touch panel.
#[derive(Clone, Copy)]
pub enum ActionStyle {
    Primary,
    Secondary,
    Text,
}

/// A labelled action, using the existing button's input, keyboard and accessibility path.
/// Uses at least 48-point targets. Tokens: `space_16/4/2`, form tokens.
pub fn action_button(ui: &mut Ui, id: Id, item: &Item, style: ActionStyle) -> Response {
    let _style = host_style(ui.ctx(), true);
    ui.push_id(id, |ui| {
        ui.add_enabled_ui(item.enabled, |ui| {
            let response = crate::scope(ui, |ui| {
                crate::button(
                    ui,
                    &item.label,
                    match style {
                        ActionStyle::Primary => crate::Button::Primary,
                        ActionStyle::Secondary => crate::Button::Normal,
                        ActionStyle::Text => crate::Button::Ghost,
                    },
                )
            });
            extend_accesskit_ancestor_bounds(ui, response.rect);
            response
        })
        .inner
    })
    .inner
}

/// A labelled 50 × 30 switch within a full row; the label and pill share one target.
/// Tokens: `space_24/16/8/6/2, font_label, accent, control_border, form_ink`.
pub fn switch(ui: &mut Ui, id: Id, label: &str, value: &mut bool) -> Response {
    let mut item = Item::action("switch", label, "");
    item.checked = Some(*value);
    let mut response = action_row(ui, id, &item);
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
}

/// The existing segment control with tablet metrics and the shared selected-state tint.
/// Tokens: form tokens, `space_8`.
pub fn segmented(ui: &mut Ui, id: Id, selected: &mut usize, options: &[&str]) -> bool {
    let _style = host_style(ui.ctx(), true);
    ui.push_id(id, |ui| crate::scope(ui, |ui| crate::segmented(ui, selected, options, crate::Segments { compact: true, ..Default::default() }))).inner
}

/// Text and search use one field builder and the native editor/IME path. `search` adds a
/// magnifier; Clear stays reachable without hover. Tokens: `space_24/16/12/8/4/2, accent, control_fill, form_ink`.
pub fn field(ui: &mut Ui, id: Id, value: &mut String, label: &str, search: bool) -> Response {
    field_with_limit(ui, id, value, label, search, usize::MAX)
}

pub(super) fn field_with_limit(ui: &mut Ui, id: Id, value: &mut String, label: &str, search: bool, limit: usize) -> Response {
    let t = Tokens::get();
    let (_, rect) = ui.allocate_space(vec2(crate::metrics::dimension(ui.available_width()), target_size()));
    let paint = rect.shrink2(vec2(0.0, t.space_2));
    let focused = ui.memory(|m| m.has_focus(id));
    ui.painter().rect(
        paint,
        t.space_12,
        if focused { t.dialog_body } else { t.form_ink.gamma_multiply(0.06) },
        if focused { egui::Stroke::new(t.space_2 / 2.0, t.accent) } else { egui::Stroke::NONE },
        egui::StrokeKind::Inside,
    );
    let left = if search { t.space_24 + t.space_12 } else { t.space_12 };
    if search {
        crate::icons::paint_ink(
            ui.painter(),
            Rect::from_center_size(pos2(rect.left() + t.space_16, rect.center().y), vec2(t.space_16, t.space_16)),
            "zoom",
            t.form_dim,
        );
    }
    let clear =
        Rect::from_min_size(pos2((rect.right() - target_size()).max(rect.left()), rect.top()), vec2(target_size().min(rect.width()), rect.height()));
    let right = if search { clear.left() } else { (rect.right() - t.space_12).max(rect.left()) };
    let editor = Rect::from_min_max(pos2((rect.left() + left).min(right), rect.top()), pos2(right, rect.bottom()));
    let mut response = ui
        .scope_builder(egui::UiBuilder::new().max_rect(editor), |ui| {
            ui.spacing_mut().interact_size.y = target_size();
            ui.add_sized(
                editor.size(),
                crate::fields::text_input(egui::TextEdit::singleline(value))
                    .id(id)
                    .char_limit(limit)
                    .frame(egui::Frame::NONE)
                    .margin(vec2(0.0, 0.0))
                    .hint_text(label)
                    .font(FontId::proportional(t.font_label)),
            )
        })
        .inner;
    crate::text_menu::keep_clipped_mobile_ime(ui, &response, true, false);
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_label(label));
    extend_accesskit_ancestor_bounds(ui, response.rect);
    if search && !value.is_empty() {
        let clear_item = Item::action("clear", solidcraft_ui_text::tr_label("Clear"), "close");
        if icon_button_at(ui, id.with("clear"), &clear_item, clear).clicked() {
            value.clear();
            response.mark_changed();
            response.request_focus();
        }
    }
    response
}

/// A value with separate decrement/increment targets. The caller owns units, expressions and
/// bounds via `next`; `None` disables that direction. Reuses the same field and action builders.
/// Tokens: [`field`], [`action_button`], `space_8`.
pub fn stepper(ui: &mut Ui, id: Id, value: &mut String, label: &str, next: impl Fn(&str, i64) -> Option<String>) -> (bool, bool) {
    let minus = next(value, -1);
    let plus = next(value, 1);
    let t = Tokens::get();
    if ui.available_width() < target_size() * 3.0 + t.space_8 * 2.0 {
        let response = field(ui, id.with("value"), value, label, false);
        let submitted = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        let mut changed = response.changed();
        ui.horizontal(|ui| {
            if step_button(ui, id.with("minus"), false, minus.is_some()).clicked()
                && let Some(text) = minus
            {
                *value = text;
                changed = true;
            }
            if step_button(ui, id.with("plus"), true, plus.is_some()).clicked()
                && let Some(text) = plus
            {
                *value = text;
                changed = true;
            }
        });
        return (submitted, changed);
    }
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            let t = Tokens::get();
            ui.spacing_mut().item_spacing.x = t.space_8;
            let mut changed = false;
            if step_button(ui, id.with("minus"), false, minus.is_some()).clicked()
                && let Some(text) = minus
            {
                *value = text;
                changed = true;
            }
            let width = (ui.available_width() - target_size() - t.space_8).max(target_size());
            let response = ui
                .allocate_ui_with_layout(vec2(width, target_size()), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(width);
                    field(ui, id.with("value"), value, label, false)
                })
                .inner;
            changed |= response.changed();
            let submitted = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if step_button(ui, id.with("plus"), true, plus.is_some()).clicked()
                && let Some(text) = plus
            {
                *value = text;
                changed = true;
            }
            (submitted, changed)
        })
        .inner
    })
    .inner
}

fn step_button(ui: &mut Ui, id: Id, increase: bool, enabled: bool) -> Response {
    let t = Tokens::get();
    let (_, rect) = ui.allocate_space(egui::Vec2::splat(target_size()));
    let item =
        Item { enabled, ..Item::action("step", solidcraft_ui_text::tr_by_id(if increase { "ui.touch.increase" } else { "ui.touch.decrease" }), "") };
    ui.painter().rect_filled(rect.shrink(t.space_2), t.space_8, t.form_ink.gamma_multiply(0.06));
    bar_button_at(ui, id, &item, rect, Some(if increase { "+" } else { "−" }))
}

/// A 52-point tool column, sharing the bar backing and icon action builder.
/// Tokens: [`bar_frame`], `space_12/2`.
pub fn icon_column<R>(ui: &mut Ui, id: Id, body: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let t = Tokens::get();
    ui.push_id(id, |ui| Container::show_backing(ui, bar_frame(ui.ctx()).corner_radius(t.space_12 as u8).inner_margin(t.space_2), body)).inner
}

/// Minimum action target. Tokens: `space_24`.
pub fn target_size() -> f32 {
    Tokens::get().space_24 * 2.0
}

/// A compact band with a complete target and two small insets. Tokens: `space_24, space_2`.
pub fn bar_height() -> f32 {
    target_size() + Tokens::get().space_2 * 2.0
}

/// A vertical touch-host list that accepts the first finger, Pencil or mouse drag.
/// Drag targets exist before a touch screen has been detected; no earlier touch is required.
pub fn scroll_area() -> egui::ScrollArea {
    egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource::ALL)
}

/// A flat control inside a shared floating bar. `caption` selects a semibold label;
/// otherwise the item's icon is shown. `lazy_children` adds a downward chevron,
/// and `selected` accents the label without giving each control its own backing.
/// The host reserves at least [`target_size`] in both directions. Tokens:
/// `space_8, space_16, space_24, font_label, form_ink, form_dim, accent, accent_soft`.
pub fn bar_button_at(ui: &mut Ui, id: Id, item: &Item, rect: Rect, caption: Option<&str>) -> Response {
    let t = Tokens::get();
    let response = interact(ui, id, item, rect);
    if rect.is_finite() && rect.is_positive() {
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        if response.enabled() && (response.hovered() || response.is_pointer_button_down_on()) {
            painter.rect_filled(rect.shrink(t.space_2), t.control_radius, t.accent_soft);
        }
        if let Some(caption) = caption {
            let ink = if !response.enabled() {
                t.form_dim
            } else if item.selected {
                t.accent
            } else {
                t.form_ink
            };
            let arrow = if item.lazy_children { t.space_16 } else { 0.0 };
            let mut job = egui::text::LayoutJob::simple(
                caption.into(),
                crate::type_face::semibold(t.font_label),
                ink,
                (rect.width() - t.space_8 * 2.0 - arrow).max(1.0),
            );
            job.wrap.max_rows = 1;
            let text = painter.layout_job(job);
            let text_rect = Rect::from_center_size(rect.center(), text.size() + vec2(arrow, 0.0));
            painter.galley(text_rect.min, text, ink);
            if item.lazy_children {
                let c = pos2(rect.right() - t.space_8 - arrow / 2.0, rect.center().y);
                let stroke = t.control_border_stroke(t.form_dim);
                painter.line_segment([c - vec2(t.space_3, t.space_2), c + vec2(0.0, t.space_2)], stroke);
                painter.line_segment([c + vec2(0.0, t.space_2), c + vec2(t.space_3, -t.space_2)], stroke);
            }
        } else {
            item.icon.as_icon().paint_plain(
                &painter,
                Rect::from_center_size(rect.center(), egui::Vec2::splat(if &*item.icon == "home" { t.space_24 } else { t.space_24 - t.space_4 })),
                if response.enabled() { 1.0 } else { 0.4 },
            );
        }
        if response.has_focus() {
            painter.add(crate::native_button_focus(ui, &response, rect));
        }
    }
    finish(ui, item, response)
}

/// A full-width action. Long labels wrap and grow the row instead of requiring hover.
/// `id` belongs to the host's presentation instance; no command is run by this control.
/// Rows share their section's backing and have a thin neutral separator, not individual boxes.
/// Selection-aware rows keep a fixed trailing slot and mark applicable actions with an accent
/// dot. Tokens: `space_24, space_16, space_8, space_3, accent, control_radius, dialog_rule, selected_bg, font_label`.
pub fn action_row(ui: &mut Ui, id: Id, item: &Item) -> Response {
    let t = Tokens::get();
    let width = crate::metrics::dimension(ui.available_width());
    let label = label_galley(ui, item, width, usize::MAX);
    let height = target_size().max(label.size().y + t.space_8 * 2.0);
    let (_, rect) = ui.allocate_space(vec2(width, height));
    paint_row(ui, id, item, rect, label)
}

/// Paint an action in a host-reserved rectangle (at least [`target_size`] in each direction).
/// Fixed bands may elide a long label; its accessible name always contains the complete label.
/// Tokens: the same tokens as [`action_row`].
pub fn action_row_at(ui: &mut Ui, id: Id, item: &Item, rect: Rect) -> Response {
    let t = Tokens::get();
    let line_height = ui.fonts_mut(|fonts| fonts.row_height(&FontId::proportional(t.font_label)));
    let lines = ((rect.height() - t.space_8 * 2.0) / line_height).floor().max(1.0) as usize;
    let label = label_galley(ui, item, crate::metrics::dimension(rect.width()), lines);
    paint_row(ui, id, item, rect, label)
}

fn paint_row(ui: &mut Ui, id: Id, item: &Item, rect: Rect, label: Arc<egui::Galley>) -> Response {
    let response = interact(ui, id, item, rect);
    if rect.is_finite() && rect.is_positive() {
        paint_background(ui, item, &response, rect, false);
        let t = Tokens::get();
        let mut row = MenuItem::from_item(item, false);
        if !item.radio {
            row.checked = None;
        }
        row.suppress_pointer_hot = true;
        row.show_label = false;
        row.shortcut = "";
        row.publish_handle = false;
        row.paint(ui, rect, &response, 0.0);
        if let Some(on) = item.checked.filter(|_| !item.radio) {
            let arrow = if item.lazy_children || !item.children.is_empty() { t.space_16 } else { 0.0 };
            let size = vec2(t.space_24 * 2.0 + t.space_2, t.space_24 + t.space_6);
            let pill = Rect::from_center_size(pos2(rect.right() - t.space_8 - arrow - size.x / 2.0, rect.center().y), size);
            crate::checks::paint_switch(ui, pill, &response, on);
        }
        let (left, right) = label_insets(item);
        let ink = if !response.enabled() {
            t.form_dim
        } else if item.danger {
            t.form_error
        } else {
            t.form_ink
        };
        let text_rect = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + vec2(left, 0.0), label.size());
        ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).galley(text_rect.min, label, ink);
        if response.enabled() && item.selection_applicable == Some(true) {
            // Before the existing check/chevron gutters. The slot stays reserved when the
            // selection changes, so neither the label nor the following rows jump.
            let center = pos2(rect.right() - right + t.space_16 / 2.0, rect.center().y);
            ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).circle_filled(center, t.space_3, t.accent);
        }
        separator(ui, rect);
        if response.has_focus() {
            ui.painter().add(crate::native_button_focus(ui, &response, rect));
        }
    }
    finish(ui, item, response)
}

/// A quiet, tappable group heading with a trailing count or navigation hint.
/// The item's complete label remains its accessible name; `title` controls only the visual title.
/// Tokens: `space_8, font_caption, form_dim, dialog_rule`.
pub fn section_header(ui: &mut Ui, id: Id, item: &Item, title: &str, trailing: &str) -> Response {
    let t = Tokens::get();
    let width = crate::metrics::dimension(ui.available_width());
    let font = crate::type_face::semibold(t.font_caption);
    let note = ui.painter().layout_no_wrap(trailing.into(), font.clone(), t.form_dim);
    let heading = ui.painter().layout(title.to_uppercase(), font, t.form_dim, (width - note.size().x - t.space_8 * 3.0).max(1.0));
    let (_, rect) = ui.allocate_space(vec2(width, target_size().max(heading.size().y + t.space_8 * 2.0)));
    let response = interact(ui, id, item, rect);
    paint_background(ui, item, &response, rect, false);
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let heading_rect = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + vec2(t.space_8, 0.0), heading.size());
    let note_rect = egui::Align2::RIGHT_CENTER.anchor_size(rect.right_center() - vec2(t.space_8, 0.0), note.size());
    painter.galley(heading_rect.min, heading, t.form_dim);
    painter.galley(note_rect.min, note, t.form_dim);
    separator(ui, rect);
    if response.has_focus() {
        painter.add(crate::native_button_focus(ui, &response, rect));
    }
    finish(ui, item, response)
}

fn separator(ui: &Ui, rect: Rect) {
    let t = Tokens::get();
    let stroke = t.control_border_stroke(t.dialog_rule);
    ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).hline(
        (rect.left() + t.space_8)..=(rect.right() - t.space_8),
        rect.bottom() - stroke.width / 2.0,
        stroke,
    );
}

/// A square icon action with the same target, state and accessible name as a full row.
/// Tokens: `space_24, control_fill, control_border, selected_bg`.
pub fn icon_button(ui: &mut Ui, id: Id, item: &Item) -> Response {
    let (_, rect) = ui.allocate_space(egui::Vec2::splat(target_size()));
    icon_button_at(ui, id, item, rect)
}

/// A centred icon in a host-reserved target, with the full label exposed to accessibility.
/// The host reserves at least [`target_size`] in each direction. Tokens: [`icon_button`].
pub fn icon_button_at(ui: &mut Ui, id: Id, item: &Item, rect: Rect) -> Response {
    let response = interact(ui, id, item, rect);
    if rect.is_finite() && rect.is_positive() {
        let t = Tokens::get();
        let visual = Rect::from_center_size(rect.center(), egui::Vec2::splat((target_size() - t.space_4).min(rect.width()).min(rect.height())));
        if item.selected || item.checked == Some(true) || (response.enabled() && response.hovered()) {
            ui.painter().rect_filled(visual, t.space_12, t.accent_soft);
        }
        let icon = Rect::from_center_size(rect.center(), egui::Vec2::splat(t.space_24 - t.space_4));
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        item.icon.as_icon().paint_plain(&painter, icon, if response.enabled() { 1.0 } else { 0.4 });
        if response.enabled() && item.selection_applicable == Some(true) {
            painter.circle_filled(visual.right_top() + vec2(-t.space_4, t.space_4), t.space_3, t.accent);
        }
        if response.has_focus() {
            painter.add(crate::native_button_focus(ui, &response, visual));
        }
    }
    finish(ui, item, response)
}

/// A 52-point circular corner action; Browser and History share the same builder.
/// Tokens: `space_24, form_ink, form_dim, dialog_body, dialog_rule, control_fill, accent, accent_soft`.
pub fn corner_disc_at(ui: &mut Ui, id: Id, item: &Item, rect: Rect) -> Response {
    let response = interact(ui, id, item, rect);
    let t = Tokens::get();
    if rect.is_finite() && rect.is_positive() {
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let fill = if item.selected || response.is_pointer_button_down_on() {
            t.accent_soft
        } else if response.enabled() && response.hovered() {
            t.control_fill
        } else {
            t.dialog_body
        };
        let ink = if !response.enabled() {
            t.form_dim
        } else if item.selected {
            t.accent
        } else {
            t.form_ink
        };
        let stroke = t.control_border_stroke(if item.selected { t.accent } else { t.dialog_rule });
        let radius = (rect.width().min(rect.height()) - stroke.width).max(0.0) / 2.0;
        painter.circle_filled(rect.center(), radius, fill);
        painter.circle_stroke(rect.center(), radius, stroke);
        crate::icons::paint_ink(&painter, Rect::from_center_size(rect.center(), egui::Vec2::splat(t.space_24)), &item.icon, ink);
        if response.has_focus() {
            painter.add(crate::native_button_focus(ui, &response, rect));
        }
    }
    finish(ui, item, response)
}

/// A compact tab at the viewport edge; the caption is rotated, but keeps its full accessible
/// name and target. Tokens: `space_16/8/3, font_label, accent, dialog_body, form_ink`.
pub fn edge_tab_at(ui: &mut Ui, id: Id, item: &Item, rect: Rect, right: bool) -> Response {
    let response = interact(ui, id, item, rect);
    let t = Tokens::get();
    if rect.is_finite() && rect.is_positive() {
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        painter.rect_filled(rect, t.space_16, t.dialog_body);
        let text =
            painter.layout(item.label.clone(), crate::type_face::semibold(t.font_label), t.form_ink, (rect.height() - t.space_16 * 2.0).max(1.0));
        let center = rect.center() + vec2(0.0, t.space_4);
        let shape = egui::epaint::TextShape::new(center - text.size() / 2.0, text, t.form_ink)
            .with_angle_and_anchor(if right { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 }, egui::Align2::CENTER_CENTER);
        painter.add(shape);
        if item.selection_applicable == Some(true) {
            painter.circle_filled(pos2(rect.center().x, rect.top() + t.space_12), t.space_3, t.accent);
        }
        if response.has_focus() {
            painter.add(crate::native_button_focus(ui, &response, rect));
        }
    }
    finish(ui, item, response)
}

/// An inline section shared by command rails and panel contents. The caller owns its outer host.
/// Tokens: `CardSurface, space_8, control_border, font_heading`.
pub fn section<R>(ui: &mut Ui, id: Id, title: &str, body: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    ui.push_id(id, |ui| {
        let t = Tokens::get();
        Container::show_backing(
            ui,
            CardSurface(t)
                .frame()
                .corner_radius(t.space_12 as u8)
                .fill(t.form_ink.gamma_multiply(0.06))
                .stroke(egui::Stroke::NONE)
                .inner_margin(t.space_8),
            |ui| {
                ui.spacing_mut().item_spacing.y = t.control_border_stroke(t.dialog_rule).width;
                if !title.is_empty() {
                    crate::section_heading(ui, title);
                }
                body(ui)
            },
        )
    })
    .inner
}

/// An inline horizontal band; it reserves 52 points with 48-point controls inside.
/// The caller owns the band's position, overflow policy and surrounding surface.
/// Tokens: `CardSurface, space_2, space_4, space_24`.
pub fn bar<R>(ui: &mut Ui, id: Id, body: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    ui.push_id(id, |ui| {
        let t = Tokens::get();
        let frame = bar_frame(ui.ctx());
        let inset = (t.space_2 - frame.stroke.width).max(0.0);
        Container::show_backing(ui, frame.inner_margin(inset), |ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            ui.spacing_mut().interact_size.y = target_size();
            ui.set_min_height(target_size());
            ui.horizontal(body).inner
        })
    })
    .inner
}

fn label_insets(item: &Item) -> (f32, f32) {
    let t = Tokens::get();
    // The existing menu painter owns the icon, optional check and submenu indicator.
    let gutter = if item.icon.as_icon().is_blank() && !(item.radio && item.checked.is_some()) { t.space_8 } else { t.space_24 + t.space_12 };
    let left = gutter + t.space_16 * item.indent.min(16) as f32;
    let check = if item.checked.is_some() && !item.radio { t.space_24 * 2.0 + t.space_2 + t.space_8 } else { 0.0 };
    let arrow = if item.lazy_children || !item.children.is_empty() { t.space_16 } else { 0.0 };
    let indicator = if item.selection_applicable.is_some() { t.space_16 } else { 0.0 };
    (left, t.space_8 + check + arrow + indicator)
}

fn label_galley(ui: &Ui, item: &Item, width: f32, lines: usize) -> Arc<egui::Galley> {
    let t = Tokens::get();
    let (left, right) = label_insets(item);
    let mut job = egui::text::LayoutJob::simple(
        solidcraft_ui_text::tr_label(&item.label).into(),
        FontId::proportional(t.font_label),
        egui::Color32::PLACEHOLDER,
        (width - left - right).max(1.0),
    );
    job.wrap.max_rows = lines;
    ui.painter().layout_job(job)
}

/// Keep enclosing `Ui` AccessKit container bounds covering visible touch controls using stock
/// egui APIs. Absolute-positioned touch controls (`*_at`) do not advance layout cursors, and
/// stock `Ui` scopes do not assign bounds to their `GenericContainer` nodes, which UIKit needs
/// non-empty on ancestors.
fn extend_accesskit_ancestor_bounds(ui: &Ui, rect: Rect) {
    let visible = rect.intersect(ui.clip_rect());
    if !visible.is_finite() || !visible.is_positive() {
        return;
    }
    let target = egui::accesskit::Rect {
        x0: f64::from(visible.min.x),
        y0: f64::from(visible.min.y),
        x1: f64::from(visible.max.x),
        y1: f64::from(visible.max.y),
    };
    let ctx = ui.ctx();
    for ancestor in ui.stack().iter() {
        ctx.accesskit_node_builder(ancestor.unique_id, |node| {
            let bounds = match node.bounds() {
                Some(existing)
                    if existing.x0.is_finite()
                        && existing.y0.is_finite()
                        && existing.x1.is_finite()
                        && existing.y1.is_finite()
                        && existing.x1 > existing.x0
                        && existing.y1 > existing.y0 =>
                {
                    egui::accesskit::Rect {
                        x0: existing.x0.min(target.x0),
                        y0: existing.y0.min(target.y0),
                        x1: existing.x1.max(target.x1),
                        y1: existing.y1.max(target.y1),
                    }
                }
                _ => target,
            };
            node.set_bounds(bounds);
        });
    }
}

fn interact(ui: &mut Ui, id: Id, item: &Item, rect: Rect) -> Response {
    let valid = rect.is_finite() && rect.is_positive();
    ui.add_enabled_ui(item.enabled && valid, |ui| {
        if valid {
            extend_accesskit_ancestor_bounds(ui, rect);
        }
        ui.interact(if valid { rect } else { Rect::ZERO }, id, Sense::click())
    })
    .inner
}

fn paint_background(ui: &Ui, item: &Item, response: &Response, rect: Rect, disc: bool) {
    let t = Tokens::get();
    let fill = if item.selected {
        t.selected_bg
    } else if response.enabled() && (response.hovered() || response.is_pointer_button_down_on()) {
        t.accent_soft
    } else {
        t.input_fill()
    };
    let border = t.control_border_stroke(t.control_border);
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    if disc {
        let diameter = rect.width().min(rect.height());
        painter.circle_filled(rect.center(), diameter / 2.0, fill);
        painter.circle_stroke(rect.center(), (diameter - border.width).max(0.0) / 2.0, border);
    } else if item.selected || (response.enabled() && (response.hovered() || response.is_pointer_button_down_on())) {
        painter.rect_filled(rect, t.space_8, fill);
    }
}

fn finish(ui: &Ui, item: &Item, response: Response) -> Response {
    let label = solidcraft_ui_text::tr_label(&item.label);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), label));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Button);
        node.set_label(label);
        node.set_selected(item.selected);
        if let Some(checked) = item.checked {
            node.set_toggled(checked.into());
        }
        if response.enabled() && item.selection_applicable == Some(true) {
            let applicable = solidcraft_ui_text::tr_by_id("ui.touch.selection_applicable");
            let description =
                item.tip.as_ref().map_or_else(|| applicable.to_owned(), |tip| format!("{} {applicable}", solidcraft_ui_text::tr_label(tip)));
            node.set_description(description);
        } else if let Some(tip) = &item.tip {
            node.set_description(solidcraft_ui_text::tr_label(tip));
        }
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.enabled() && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if let Some(tip) = &item.tip {
        if response.enabled() { response.backing_on_hover_text(tip) } else { response.backing_on_disabled_hover_text(tip) }
    } else {
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{context, key, pointer, raw_frame, text_shapes};
    use egui::{Event, RawInput};

    fn frame(ctx: &egui::Context, width: f32, events: Vec<Event>, draw: impl FnMut(&mut Ui)) -> egui::FullOutput {
        raw_frame(
            ctx,
            RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))), focused: true, events, ..Default::default() },
            draw,
        )
    }

    fn tap(at: egui::Pos2, pressed: bool) -> Vec<Event> {
        let mut events = pointer(at, pressed);
        events.push(Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: if pressed { egui::TouchPhase::Start } else { egui::TouchPhase::End },
            pos: at,
            force: None,
        });
        if !pressed {
            events.push(Event::PointerGone);
        }
        events
    }

    #[test]
    fn touch_fields_keep_independent_native_editors_and_clear_without_losing_focus() {
        let ctx = context();
        let search = Id::unique("component-search");
        let other = Id::unique("component-other");
        let mut a = "fil".to_owned();
        let mut b = "Bracket".to_owned();
        let mut draw = |events| {
            frame(&ctx, 320.0, events, |ui| {
                field(ui, search, &mut a, "Search", true);
                field(ui, other, &mut b, "Name", false);
            })
        };
        draw(vec![]);
        let at = ctx.read_response(search).unwrap().rect.center();
        draw(tap(at, true));
        draw(tap(at, false));
        draw(vec![Event::Text("x".into())]);
        let clear = ctx.read_response(search.with("clear")).unwrap().rect;
        assert!(clear.width() >= 48.0 && clear.height() >= 48.0);
        draw(tap(clear.center(), true));
        draw(tap(clear.center(), false));
        assert!(a.is_empty());
        assert_eq!(b, "Bracket");
        assert!(ctx.memory(|m| m.has_focus(search)));
    }

    #[test]
    fn touch_stepper_keeps_bounds_and_complete_targets_in_narrow_forms() {
        for width in [144.0, 320.0] {
            let ctx = context();
            let id = Id::unique("component-stepper");
            let mut value = "3".to_owned();
            let mut draw = |events| {
                frame(&ctx, width, events, |ui| {
                    stepper(ui, id, &mut value, "Count", |text, step| {
                        let number = text.parse::<i64>().ok()?.checked_add(step)?;
                        (2..=4).contains(&number).then(|| number.to_string())
                    });
                });
                value.clone()
            };
            draw(vec![]);
            for (direction, expected) in [("minus", "2"), ("minus", "2"), ("plus", "3"), ("plus", "4"), ("plus", "4")] {
                let target = ctx.read_response(id.with(direction)).unwrap().rect;
                assert!(target.width() >= 48.0 && target.height() >= 48.0 && ctx.content_rect().contains_rect(target));
                draw(tap(target.center(), true));
                assert_eq!(draw(tap(target.center(), false)), expected);
            }
        }
    }

    #[test]
    fn touch_action_labels_contrast_with_the_visible_card_in_both_themes() {
        for tokens in [Tokens::light(), Tokens::dark()] {
            let _theme = solidcraft_theme::scoped_tokens(tokens);
            let ctx = context();
            let output = frame(&ctx, 320.0, vec![], |ui| {
                for (label, style) in [("Done", ActionStyle::Primary), ("Cancel", ActionStyle::Secondary)] {
                    action_button(ui, Id::unique(label), &Item::action(label, label, ""), style);
                }
            });
            for (label, fill) in [("Done", tokens.form_ink), ("Cancel", tokens.form_ink.gamma_multiply(0.06))] {
                let text = text_shapes(&output).find(|text| text.galley.text() == label).unwrap();
                let ink = text.galley.job.sections[0].format.color;
                let background = solidcraft_theme::composite(fill, tokens.dialog_body);
                assert!(solidcraft_theme::contrast_ratio(ink, background) >= 4.5, "{label} must remain readable over its visible backing");
            }
        }
    }

    #[test]
    fn touch_value_choices_activate_and_host_style_restores_the_desktop() {
        let ctx = context();
        let base = Tokens::get();
        let id = Id::unique("component-switch");
        let mut on = false;
        let mut selected = 0;
        let mut draw = |events| {
            frame(&ctx, 320.0, events, |ui| {
                let _touch = host_style(&ctx, true);
                assert!(active(&ctx));
                switch(ui, id, "Labels", &mut on);
                segmented(ui, Id::unique("component-choice"), &mut selected, &["Labels", "Icons only"]);
            })
        };
        draw(vec![]);
        let target = ctx.read_response(id).unwrap().rect;
        draw(tap(target.center(), true));
        let output = draw(tap(target.center(), false));
        let choice = text_shapes(&output).find(|text| text.galley.text() == "Icons only").unwrap().visual_bounding_rect().center();
        draw(tap(choice, true));
        draw(tap(choice, false));
        assert!(on);
        assert_eq!(selected, 1);
        assert!(!active(&ctx));
        assert_eq!(Tokens::get(), base);
    }

    #[test]
    fn host_style_keeps_live_theme_changes_and_restores_only_metrics() {
        let ctx = context();
        let _palette = solidcraft_theme::scoped_tokens(Tokens::dark());
        for enabled in [false, true] {
            solidcraft_theme::set_custom(Some(solidcraft_theme::Custom { dark: solidcraft_theme::is_dark(), tokens: Tokens::dark() }));
            let changed = solidcraft_theme::Custom { dark: solidcraft_theme::is_dark(), tokens: Tokens::light() };
            {
                let _touch = host_style(&ctx, enabled);
                solidcraft_theme::set_custom(Some(changed));
                assert_eq!(Tokens::get().panel, changed.tokens.panel);
                if enabled {
                    assert!(Tokens::get().control_height >= 48.0);
                }
            }
            assert_eq!(solidcraft_theme::custom(), Some(changed), "a host scope must not roll back a theme change");
            assert_eq!(Tokens::get().control_height, changed.tokens.control_height);
        }
    }

    #[test]
    fn touch_row_finger_release_activates_once_and_disabled_rows_do_not_activate() {
        for enabled in [true, false] {
            let ctx = context();
            let mut item = Item::action("apply", "Apply", "finish");
            item.enabled = enabled;
            let id = Id::unique("touch-test-action");
            let mut rect = Rect::NOTHING;
            frame(&ctx, 320.0, vec![], |ui| {
                rect = action_row(ui, id, &item).rect;
            });
            let mut clicks = 0;
            for events in [tap(rect.center(), true), tap(rect.center(), false), vec![]] {
                frame(&ctx, 320.0, events, |ui| {
                    clicks += usize::from(action_row(ui, id, &item).clicked());
                });
            }
            assert_eq!(clicks, usize::from(enabled));
            assert!(rect.height() >= 48.0 && rect.width() >= 48.0);
        }
    }

    #[test]
    fn selection_dots_preserve_wrapping_targets_and_accessibility_in_both_themes() {
        for tokens in [Tokens::light(), Tokens::dark()] {
            let _tokens = solidcraft_theme::scoped_tokens(tokens);
            for width in [240.0, 320.0] {
                let ctx = context();
                ctx.enable_accesskit();
                let id = Id::unique("touch-applicable");
                let mut geometry = None;
                for (applicable, enabled) in [(false, true), (true, true), (true, false), (false, true)] {
                    let item = Item {
                        selection_applicable: Some(applicable),
                        enabled,
                        checked: Some(false),
                        lazy_children: true,
                        ..Item::action("apply", "Apply to the selected construction elements", "move")
                    };
                    let mut rect = Rect::NOTHING;
                    let output = frame(&ctx, width, vec![], |ui| rect = action_row(ui, id, &item).rect);
                    let text = text_shapes(&output).find(|text| text.galley.text() == item.label).unwrap();
                    let next = (rect, text.visual_bounding_rect());
                    assert_eq!(*geometry.get_or_insert(next), next, "selection must not change wrapping or target placement");
                    let dots: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|shape| match &shape.shape {
                            egui::Shape::Circle(circle) if circle.radius == tokens.space_3 && circle.fill == tokens.accent => Some(circle),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(dots.len(), usize::from(applicable && enabled));
                    if let Some(dot) = dots.first() {
                        assert!(dot.center.x - dot.radius > text.visual_bounding_rect().right());
                        assert!(dot.center.x + dot.radius < rect.right() - tokens.space_24 - tokens.space_16);
                    }
                    let tree = output.platform_output.accesskit_update.unwrap();
                    let node = &tree.nodes.iter().find(|(node_id, _)| *node_id == id.accesskit_id()).unwrap().1;
                    assert_eq!(node.label(), Some(item.label.as_str()));
                    assert_eq!(node.is_disabled(), !enabled);
                    assert_eq!(node.description(), (applicable && enabled).then(|| solidcraft_ui_text::tr_by_id("ui.touch.selection_applicable")));
                }
            }
        }
    }

    #[test]
    fn touch_rows_wrap_long_labels_and_keep_both_buttons_inside_narrow_sections() {
        let label = "Ausgewählte Konstruktionselemente gemeinsam verschieben";
        for width in [240.0, 320.0, 768.0] {
            let ctx = context();
            let mut rows = Vec::new();
            let mut card = Rect::NOTHING;
            let output = frame(&ctx, width, vec![], |ui| {
                rows.clear();
                card = section(ui, Id::unique("touch-section"), "Werkzeuge", |ui| {
                    for i in 0..2 {
                        rows.push(action_row(ui, Id::unique(("row", i)), &Item::action("move", label, "move")).rect);
                    }
                })
                .response
                .rect;
            });
            assert!(ctx.content_rect().contains_rect(card), "{width}: {card:?}");
            assert!(!rows[0].intersects(rows[1]));
            assert!(rows.iter().all(|r| r.height() >= 48.0 && card.contains_rect(*r)));
            assert_eq!(text_shapes(&output).filter(|text| text.galley.text() == label && !text.galley.elided).count(), 2);
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text() == label
                {
                    assert!(shape.clip_rect.contains_rect(text.visual_bounding_rect()));
                    assert!(card.contains_rect(text.visual_bounding_rect()));
                }
            }
        }
    }

    #[test]
    fn touch_section_commands_stay_reachable_when_a_reserved_rail_collapses_and_restores() {
        let ctx = context();
        for collapsed in [false, true, false] {
            let rail = Rect::from_min_size(pos2(8.0, 76.0), if collapsed { vec2(52.0, 52.0) } else { vec2(216.0, 500.0) });
            let mut rows = Vec::new();
            let mut clip = Rect::NOTHING;
            let mut area = Rect::NOTHING;
            for _ in 0..4 {
                frame(&ctx, 768.0, vec![], |_| {
                    rows.clear();
                    area = Container::floating_card(crate::Surface::Chrome)
                        .area(Id::unique("touch-reserved-rail"))
                        .fixed_pos(rail.min)
                        .constrain(false)
                        .show(&ctx, |ui| {
                            // A fixed host reserves both axes; max_height on its ScrollArea
                            // only limits available space and cannot restore a collapsed Area.
                            ui.set_width(rail.width());
                            ui.set_height(rail.height());
                            ui.set_clip_rect(ui.clip_rect().intersect(rail));
                            let header = Rect::from_min_size(rail.min, vec2(rail.width(), target_size()));
                            action_row_at(ui, Id::unique("touch-rail-header"), &Item::action("tools", "Tools", "list"), header);
                            if collapsed {
                                return;
                            }
                            ui.advance_cursor_after_rect(Rect::from_min_max(rail.min, pos2(rail.right(), header.bottom() + Tokens::get().space_8)));
                            scroll_area().id_salt("touch-rail-scroll").max_height((rail.bottom() - ui.cursor().top()).max(0.0)).show(ui, |ui| {
                                section(ui, Id::unique("touch-rail-section"), "", |ui| {
                                    clip = ui.clip_rect();
                                    for (id, label, icon) in [("section", "Sketch · 9", ""), ("create", "New Sketch", "sketch")] {
                                        rows.push(action_row(ui, Id::unique(("touch-rail-row", id)), &Item::action(id, label, icon)).rect);
                                    }
                                });
                            });
                        })
                        .response
                        .rect;
                });
            }
            assert_eq!(area, rail, "the reserved host survives collapsed={collapsed}");
            if collapsed {
                assert!(rows.is_empty());
            } else {
                assert_eq!(rows.len(), 2);
                for row in &rows {
                    assert!(row.width() >= 150.0 && row.height() >= target_size(), "row={row:?}, clip={clip:?}, rail={rail:?}");
                    assert!(clip.contains_rect(*row), "row={row:?}, clip={clip:?}, rail={rail:?}");
                }
                assert!(!rows[0].intersects(rows[1]));
            }
        }
    }

    #[test]
    fn touch_buttons_keep_full_accessible_labels_and_their_selection_state() {
        for icon_only in [false, true] {
            let ctx = context();
            ctx.enable_accesskit();
            let id = Id::unique("touch-accessible");
            let mut item = Item::action("mode", "Select faces and edges", "select");
            item.selected = true;
            item.checked = Some(true);
            item.enabled = false;
            item.tip = Some("Unavailable while the current tool is active".into());
            let output = frame(&ctx, 320.0, vec![], |ui| {
                if icon_only {
                    icon_button(ui, id, &item);
                } else {
                    action_row(ui, id, &item);
                }
            });
            let tree = output.platform_output.accesskit_update.unwrap();
            let (_, node) = tree.nodes.iter().find(|(_, n)| n.label() == Some(item.label.as_str())).unwrap();
            assert_eq!(node.role(), egui::accesskit::Role::Button);
            assert!(node.is_disabled());
            assert_eq!(node.is_selected(), Some(true));
            assert_eq!(node.toggled(), Some(egui::accesskit::Toggled::True));
            assert_eq!(node.description(), item.tip.as_deref());
        }
    }

    #[test]
    fn touch_bar_contains_complete_disc_targets_and_keyboard_activates_the_focused_one() {
        let ctx = context();
        let id = Id::unique("touch-disc");
        let item = Item::action("fit", "Fit model in view", "fit");
        let mut band = Rect::NOTHING;
        let mut button = Rect::NOTHING;
        let mut clicks = 0;
        let mut draw = |ui: &mut Ui| {
            band = bar(ui, Id::unique("touch-bar"), |ui| {
                let response = icon_button(ui, id, &item);
                button = response.rect;
                clicks += usize::from(response.clicked());
            })
            .response
            .rect;
        };
        frame(&ctx, 320.0, vec![], &mut draw);
        frame(&ctx, 320.0, key(egui::Key::Tab), &mut draw);
        frame(&ctx, 320.0, vec![], &mut draw);
        assert!(ctx.memory(|m| m.has_focus(id)));
        frame(&ctx, 320.0, key(egui::Key::Enter), &mut draw);
        frame(&ctx, 320.0, vec![], &mut draw);
        assert_eq!(clicks, 1);
        assert_eq!(button.size(), egui::Vec2::splat(48.0));
        assert_eq!(band.height(), bar_height());
        assert!(band.contains_rect(button));
        assert!(ctx.content_rect().contains_rect(band));
    }

    #[test]
    fn touch_row_at_keeps_the_reserved_target_and_publishes_the_full_name() {
        let ctx = context();
        ctx.enable_accesskit();
        let rect = Rect::from_min_size(pos2(40.0, 20.0), vec2(80.0, 48.0));
        let item = Item::action("document", "A very long document title that cannot fit in a header", "document_browser");
        let id = Id::unique("touch-header");
        let mut response = None;
        let output = frame(&ctx, 320.0, vec![], |ui| {
            response = Some(action_row_at(ui, id, &item, rect));
        });
        assert_eq!(response.unwrap().rect, rect);
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        let button = tree.nodes.iter().find(|(_, n)| n.label() == Some(item.label.as_str())).map(|(_, n)| n).unwrap();
        let button_bounds = button.bounds().unwrap();
        assert!(button_bounds.x0 <= f64::from(rect.left()) + 0.5 && button_bounds.x1 >= f64::from(rect.right()) - 0.5);
        // Stock egui gives the enclosing scope non-empty bounds covering the absolute button.
        let parent_covers = tree.nodes.iter().any(|(node_id, node)| {
            node.children().contains(&id.accesskit_id())
                && node
                    .bounds()
                    .is_some_and(|b| b.x0 <= button_bounds.x0 && b.y0 <= button_bounds.y0 && b.x1 >= button_bounds.x1 && b.y1 >= button_bounds.y1)
                && *node_id != id.accesskit_id()
        });
        assert!(parent_covers, "enclosing AccessKit container must cover absolute touch button");
        assert!(text_shapes(&output).any(|text| text.galley.text() == item.label && text.galley.elided));
    }

    #[test]
    fn touch_absolute_button_bounds_stay_within_clipped_enclosing_accesskit_containers() {
        let ctx = context();
        ctx.enable_accesskit();
        let area = Rect::from_min_max(pos2(100.0, 60.0), pos2(500.0, 260.0));
        let clip = Rect::from_min_max(pos2(120.0, 80.0), pos2(460.0, 180.0));
        let button_rect = Rect::from_min_max(pos2(140.0, 100.0), pos2(240.0, 148.0));
        let item = Item::action("sketch.create", "Create Sketch", "sketch");
        let id = Id::unique("touch-clipped-absolute");
        let mut containers = Vec::new();
        let output =
            ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0))), ..Default::default() }, |ui| {
                containers.clear();
                ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                    ui.set_clip_rect(clip);
                    containers.push(ui.unique_id().accesskit_id());
                    ui.scope(|ui| {
                        containers.push(ui.unique_id().accesskit_id());
                        let _ = action_row_at(ui, id, &item, button_rect);
                        assert!(!ui.min_rect().is_positive());
                    });
                });
            });
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        let node = |target| &tree.nodes.iter().find(|(node_id, _)| *node_id == target).unwrap().1;
        let button = node(id.accesskit_id());
        assert_eq!(button.role(), egui::accesskit::Role::Button);
        assert!(button.supports_action(egui::accesskit::Action::Click));
        let button_bounds = button.bounds().unwrap();
        for container_id in containers {
            let bounds = node(container_id).bounds().expect("UIKit ancestors need real bounds");
            assert!(bounds.x0 <= button_bounds.x0 && bounds.y0 <= button_bounds.y0);
            assert!(bounds.x1 >= button_bounds.x1 && bounds.y1 >= button_bounds.y1);
            assert!(bounds.x0 >= f64::from(clip.left()));
            assert!(bounds.y0 >= f64::from(clip.top()));
            assert!(bounds.x1 <= f64::from(clip.right()));
            assert!(bounds.y1 <= f64::from(clip.bottom()));
        }
        output.drop_without_applying_deltas();
    }

    #[test]
    fn touch_icon_button_at_centres_the_icon_and_activates_the_reserved_target() {
        let ctx = context();
        ctx.enable_accesskit();
        let rect = Rect::from_min_size(pos2(40.0, 20.0), vec2(52.0, 52.0));
        let painted = std::sync::Arc::new(std::sync::Mutex::new(Rect::NOTHING));
        let icon_rect = painted.clone();
        let item = Item {
            icon: crate::menu::ItemIcon::paint(move |_, rect, _| *icon_rect.lock().unwrap() = rect),
            ..Item::action("browser", "Open the document browser", "")
        };
        let id = Id::unique("touch-reserved-disc");
        let mut clicks = 0;
        let mut draw = |ui: &mut Ui| {
            let response = icon_button_at(ui, id, &item, rect);
            assert_eq!(response.rect, rect);
            clicks += usize::from(response.clicked());
        };
        let output = frame(&ctx, 320.0, vec![], &mut draw);
        assert_eq!(
            *painted.lock().unwrap(),
            Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)),
            "the wireframe uses a 20-point bar icon"
        );
        assert!(!text_shapes(&output).any(|text| text.galley.text() == item.label));
        assert!(
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, n)| { n.role() == egui::accesskit::Role::Button && n.label() == Some(item.label.as_str()) })
        );
        frame(&ctx, 320.0, tap(rect.center(), true), &mut draw);
        frame(&ctx, 320.0, tap(rect.center(), false), &mut draw);
        frame(&ctx, 320.0, vec![], &mut draw);
        assert_eq!(clicks, 1);
    }

    #[test]
    fn touch_row_scroll_drag_reveals_later_actions_without_activating_one() {
        fn list(ui: &mut Ui, rows: &mut Vec<Rect>, clicks: &mut usize) {
            rows.clear();
            scroll_area().max_height(120.0).show(ui, |ui| {
                for index in 0..10 {
                    let response = action_row(ui, Id::unique(("scroll-row", index)), &Item::action("tool", "Tool action", "edit"));
                    rows.push(response.rect);
                    *clicks += usize::from(response.clicked());
                }
            });
        }
        for finger in [true, false] {
            let ctx = context();
            let mut rows = Vec::new();
            let mut clicks = 0;
            // Settle layout without announcing a touch screen or sending a prior gesture.
            for _ in 0..2 {
                frame(&ctx, 240.0, vec![], |ui| list(ui, &mut rows, &mut clicks));
            }
            assert!(!ctx.input(|input| input.has_touch_screen()));
            let initial = rows.clone();
            let start = initial[1].center();
            let end = start - vec2(0.0, 80.0);
            let press = |at, pressed| if finger { tap(at, pressed) } else { pointer(at, pressed) };
            let mut draw = |ui: &mut Ui| list(ui, &mut rows, &mut clicks);
            frame(&ctx, 240.0, press(start, true), &mut draw);
            for step in 1..=6 {
                let pos = start.lerp(end, step as f32 / 6.0);
                let mut events = vec![Event::PointerMoved(pos)];
                if finger {
                    events.push(Event::Touch {
                        device_id: egui::TouchDeviceId(1),
                        id: egui::TouchId(1),
                        phase: egui::TouchPhase::Move,
                        pos,
                        force: None,
                    });
                }
                frame(&ctx, 240.0, events, &mut draw);
            }
            frame(&ctx, 240.0, press(end, false), &mut draw);
            frame(&ctx, 240.0, vec![], &mut draw);
            assert_eq!(clicks, 0, "scrolling a list must not run the action underneath the pointer; finger={finger}");
            assert!(rows[2].top() < initial[2].top() - 40.0, "the next action must move into reach; finger={finger}: {rows:?}");
            assert!(rows[2].top() >= 0.0 && rows[2].bottom() <= 120.0, "finger={finger}: {:?}", rows[2]);
        }
    }
}
