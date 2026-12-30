//! Named values that can be copied: rows whose names, values and Copy buttons line up, or names that
//! wrap to the width.
use crate::ui_kit::{self, BackingTooltipExt as _};
use egui::{Align, Layout, Rect, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::Readout;

/// The Copy button of `entry` in `rect`.
fn copy_button(ui: &mut egui::Ui, namespace: &str, entry: &Readout, rect: Rect) {
    let key = entry.key.as_str();
    // In the place given, taking none of its own from the rows.
    let mut place = ui.new_child(egui::UiBuilder::new().id_salt((key, "copy")).max_rect(rect));
    let button = ui_kit::icon_button_at(&mut place, rect, "copy", solidcraft_ui_text::tr_label("Copy"));
    crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
    if button.clicked() {
        ui.ctx().copy_text(entry.copy_text.clone());
    }
}

/// Rows of a name, wrapping to the width, with its Copy button at its end and any value under it.
pub(super) fn wrapped(ui: &mut egui::Ui, namespace: &str, rows: &[Readout], hovered: &mut Option<usize>) {
    for (i, entry) in rows.iter().enumerate() {
        let Readout { key, name, value, copy, flagged, .. } = entry;
        let top = ui.cursor().top();
        let text = |ui: &mut egui::Ui| ui_kit::text(ui, name, ui_kit::Text::Report(&format!("{key}_name"), *flagged)).rect;
        let named = if *copy {
            ui.horizontal_top(|ui| {
                let size = Tokens::get().form_close_size;
                let width = (ui.available_width() - size - ui.spacing().item_spacing.x).max(0.0);
                let named = ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), text).inner;
                let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
                copy_button(ui, namespace, entry, rect);
                named
            })
            .inner
        } else {
            text(ui)
        };
        let shown = if value.is_empty() { named } else { ui_kit::text(ui, value, ui_kit::Text::Report(&format!("{key}_value"), *flagged)).rect };
        crate::scenario::publish_rect(&format!("dialog:report:{key}"), shown);
        let row = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
        crate::scenario::publish_target(&format!("dialog:row:{name}"), row);
        if ui.rect_contains_pointer(row) {
            *hovered = Some(i);
        }
    }
}

/// Rows of a name, its value and its Copy button, each in line with the other rows' and with those of
/// the readouts above and below: names from the left after the room for a mark, values up to the
/// buttons at the right edge. A row to choose has its mark filled when it is the one shown. Over a row
/// that can be copied, a tooltip has the text that Copy gives. A value that does not fit beside its name goes under it, and the second unit's always does.
pub(super) fn lined_up(ui: &mut egui::Ui, namespace: &str, rows: &[Readout], chosen: &mut Option<usize>, hovered: &mut Option<usize>) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, entry) in rows.iter().enumerate() {
            let (row, clicked) = lined_up_row(ui, namespace, entry);
            if ui.rect_contains_pointer(row) {
                *hovered = Some(i);
            }
            if clicked {
                *chosen = Some(i);
            }
        }
    });
}

/// One row of [`lined_up`]: where it is, and whether it was chosen.
fn lined_up_row(ui: &mut egui::Ui, namespace: &str, entry: &Readout) -> (Rect, bool) {
    let t = Tokens::get();
    let Readout { key, name, value, secondary, selected, copy, .. } = entry;
    let (line, button, small) = (ui_kit::row_height(), t.form_close_size, egui::FontId::proportional(t.font_small));
    let width = ui.available_width();
    // What a line has for its words: the mark before them and the button after them left out.
    let words = (width - t.space_16 - button - t.space_4).max(0.0);
    let value_width = if value.is_empty() { 0.0 } else { ui_kit::ContentWidth::label(ui, value) };
    let beside = ui_kit::ContentWidth::label(ui, name) + t.space_8 + value_width <= words;
    let second_height = if secondary.is_some() { ui.fonts_mut(|fonts| fonts.row_height(&small)) + t.space_4 } else { 0.0 };
    let height = if beside { line } else { 2.0 * line - t.space_6 } + second_height;
    let sense = if selected.is_some() { egui::Sense::click() } else { egui::Sense::hover() };
    let (row, response) = ui.push_id(key, |ui| ui.allocate_exact_size(vec2(width, height), sense)).inner;
    if let Some(active) = selected {
        if ui.rect_contains_pointer(row) {
            ui.painter().rect_filled(row, t.control_radius, t.hover);
        }
        let mark = pos2(row.left() + t.space_6, row.top() + line / 2.0);
        ui.painter().circle_stroke(mark, t.space_4, egui::Stroke::new(1.0, if *active { t.form_primary } else { t.form_dim }));
        if *active {
            ui.painter().circle_filled(mark, t.space_2, t.form_primary);
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), *active, format!("{name} {value}")));
        crate::scenario::publish_target(&format!("dialog:list:{key}"), row);
    }
    let left = row.left() + t.space_16;
    let right = left + words;
    // In the row's own place, which already has the room for them. A text cut short has the whole of
    // it as its tooltip; a click on one is a click on the row.
    let cell = |ui: &mut egui::Ui, part: &str, rect: Rect, text: &str| {
        let layout = Layout::left_to_right(Align::Center);
        let mut place = ui.new_child(egui::UiBuilder::new().id_salt((key, part)).max_rect(rect).layout(layout));
        place.style_mut().interaction.selectable_labels = false;
        ui_kit::text(&mut place, text, ui_kit::Text::Inline);
    };
    let name_right = if beside { right - value_width - t.space_8 } else { right };
    cell(ui, "name", Rect::from_min_max(pos2(left, row.top()), pos2(name_right, row.top() + line)), name);
    let mut bottom = row.top() + line;
    if !value.is_empty() {
        if !beside {
            bottom += line - t.space_6;
        }
        let rect = Rect::from_min_max(pos2((right - value_width).max(left), bottom - line), pos2(right, bottom));
        cell(ui, "value", rect, value);
        crate::scenario::publish_rect(&format!("dialog:report:{key}"), rect);
    }
    if let Some(text) = secondary {
        let galley = ui.painter().layout_no_wrap(text.clone(), small, t.form_dim);
        let rect = Rect::from_min_size(pos2((right - galley.size().x).max(left), bottom - t.space_4), galley.size());
        ui.painter().galley(rect.min, galley, t.form_dim);
        crate::scenario::publish_rect(&format!("dialog:report:{key}:secondary"), rect);
    }
    if *copy {
        // Up to the button, whose own tooltip says what it does, and beside the list, whose other rows
        // stay readable.
        let words = Rect::from_min_max(row.min, pos2(right, row.bottom()));
        ui.interact(words, response.id.with("whole"), egui::Sense::hover()).backing_on_hover_text_beside(row, &entry.copy_text);
        let middle = pos2(row.right() - button / 2.0, row.top() + line / 2.0);
        copy_button(ui, namespace, entry, Rect::from_center_size(middle, vec2(button, button)));
    }
    crate::scenario::publish_target(&format!("dialog:row:{name}"), row);
    (row, selected.is_some() && response.clicked())
}
