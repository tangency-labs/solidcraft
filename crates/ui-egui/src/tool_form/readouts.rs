//! Named values that can be copied: rows whose names, values and buttons line up, or names that wrap to
//! the width. A row can have a button of its own after Copy.
use crate::ui_kit::{self, BackingTooltipExt as _};
use egui::{Align, Layout, Rect, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::{Readout, ReadoutAction};

/// What the pointer did to the rows, by their index.
pub(super) struct Events<'a> {
    pub chosen: &'a mut Option<usize>,
    pub hovered: &'a mut Option<usize>,
    pub acted: &'a mut Option<usize>,
}

/// How wide a row's own button is.
fn action_width(ui: &egui::Ui, action: &ReadoutAction) -> f32 {
    if action.icon.is_some() { Tokens::get().form_close_size } else { ui_kit::ContentWidth::button(ui, &action.label) }
}

/// The buttons of a row in `ends`, its right end: Copy beside the value, then the row's own at the edge.
/// Whether its own was pressed.
fn buttons(ui: &mut egui::Ui, namespace: &str, entry: &Readout, ends: Rect) -> bool {
    let key = entry.key.as_str();
    let size = vec2(Tokens::get().form_close_size, Tokens::get().form_close_size);
    // Each in the place given, taking none of its own from the rows. Copy keeps its place in a row that
    // has no button of its own.
    if entry.copy {
        let copy = Rect::from_center_size(pos2(ends.left() + size.x / 2.0, ends.center().y), size);
        let mut place = ui.new_child(egui::UiBuilder::new().id_salt((key, "copy")).max_rect(copy));
        let button = ui_kit::icon_button_at(&mut place, copy, "copy", solidcraft_ui_text::tr_label("Copy"));
        crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
        if button.clicked() {
            ui.ctx().copy_text(entry.copy_text.clone());
        }
    }
    let Some(action) = &entry.action else { return false };
    let rect = ends.with_min_x(ends.right() - action_width(ui, action));
    let layout = Layout::right_to_left(Align::Center);
    let mut place = ui.new_child(egui::UiBuilder::new().id_salt((key, action.key)).max_rect(rect).layout(layout));
    let show = |ui: &mut egui::Ui| match action.icon {
        Some(icon) => ui_kit::icon_button_at(ui, Rect::from_center_size(rect.center(), size), icon, &action.help),
        None => ui_kit::button(ui, action.label.as_str(), ui_kit::Button::Small).backing_on_hover_text(&action.help),
    };
    let response = place.add_enabled_ui(action.enabled, show).inner.backing_on_disabled_hover_text(&action.help);
    crate::scenario::publish_target(&format!("{namespace}:{}:{key}", action.key), response.rect);
    // One press, one action: once a row is deleted, the next one is under the pointer.
    response.clicked() && !response.double_clicked()
}

/// How much of a row's right end [`buttons`] takes, with `action` for its own.
fn buttons_width(action: f32) -> f32 {
    let t = Tokens::get();
    t.form_close_size + if action > 0.0 { t.space_4 + action } else { 0.0 }
}

/// Rows of a name, wrapping to the width, with its buttons at its end and any value under it.
pub(super) fn wrapped(ui: &mut egui::Ui, namespace: &str, rows: &[Readout], events: &mut Events<'_>) {
    for (i, entry) in rows.iter().enumerate() {
        let Readout { key, name, value, copy, flagged, action, .. } = entry;
        let top = ui.cursor().top();
        let text = |ui: &mut egui::Ui| ui_kit::text(ui, name, ui_kit::Text::Report(&format!("{key}_name"), *flagged)).rect;
        let named = if *copy || action.is_some() {
            ui.horizontal_top(|ui| {
                let ends = buttons_width(action.as_ref().map_or(0.0, |action| action_width(ui, action)));
                let width = (ui.available_width() - ends - ui.spacing().item_spacing.x).max(0.0);
                let named = ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), text).inner;
                let (rect, _) = ui.allocate_exact_size(vec2(ends, Tokens::get().form_close_size), egui::Sense::hover());
                if buttons(ui, namespace, entry, rect) {
                    *events.acted = Some(i);
                }
                named
            })
            .inner
        } else {
            text(ui)
        };
        let shown = if value.is_empty() { named } else { ui_kit::text(ui, value, ui_kit::Text::Report(&format!("{key}_value"), *flagged)).rect };
        crate::scenario::publish_rect(&format!("dialog:report:{key}"), shown);
        note(ui, entry);
        let row = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
        crate::scenario::publish_target(&format!("dialog:row:{name}"), row);
        if ui.rect_contains_pointer(row) {
            *events.hovered = Some(i);
        }
    }
}

/// The line under a row that says why it is as it is.
fn note(ui: &mut egui::Ui, entry: &Readout) {
    let Some(text) = &entry.note else { return };
    let key = format!("{}_note", entry.key);
    let kind = if entry.flagged { ui_kit::Text::Report(&key, true) } else { ui_kit::Text::Note(&key) };
    ui_kit::Table::row_note(ui, |ui| {
        ui_kit::text(ui, text, kind);
    });
}

/// Rows of a name, its value and its buttons, each in line with the other rows' and with those of the
/// readouts above and below that keep the same `room` for a button of a row's own: names from the left
/// after the room for a mark, values up to the buttons at the right edge. A row to choose has its mark
/// filled when it is the one shown. Over a row that can be copied, a tooltip has the text that Copy
/// gives. A value that does not fit beside its name goes under it, and the second unit's always does.
pub(super) fn lined_up(ui: &mut egui::Ui, namespace: &str, room: &str, rows: &[Readout], events: &mut Events<'_>) {
    let room = if room.is_empty() { 0.0 } else { ui_kit::ContentWidth::button(ui, room) };
    let action = rows.iter().filter_map(|entry| entry.action.as_ref()).map(|action| action_width(ui, action)).fold(room, f32::max);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, entry) in rows.iter().enumerate() {
            let RowEvents { rect, chosen, acted } = lined_up_row(ui, namespace, entry, buttons_width(action));
            note(ui, entry);
            if ui.rect_contains_pointer(rect) {
                *events.hovered = Some(i);
            }
            if chosen {
                *events.chosen = Some(i);
            }
            if acted {
                *events.acted = Some(i);
            }
        }
    });
}

/// Where a row of [`lined_up`] is, whether it was chosen, and whether its own button was pressed.
struct RowEvents {
    rect: Rect,
    chosen: bool,
    acted: bool,
}

/// One row of [`lined_up`], whose buttons take `ends` of its right end.
fn lined_up_row(ui: &mut egui::Ui, namespace: &str, entry: &Readout, ends: f32) -> RowEvents {
    let t = Tokens::get();
    let Readout { key, name, value, secondary, selected, copy, .. } = entry;
    let (line, small) = (ui_kit::row_height(), egui::FontId::proportional(t.font_small));
    let width = ui.available_width();
    // What a line has for its words: the mark before them and the buttons after them left out.
    let words = (width - t.space_16 - ends - t.space_4).max(0.0);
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
        // As a row of a table: an outline for who comes here with the keyboard.
        if response.has_focus() {
            ui.painter().add(ui_kit::CardSurface(t).focus(row, t.control_radius));
        }
        let said = format!("{name} {value} {}", secondary.as_deref().unwrap_or_default());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), *active, said.trim_end()));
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
        // One too long for the row ends in "…": the row's tooltip has the whole of it.
        let mut line = egui::text::LayoutJob::simple_singleline(text.clone(), small, t.form_dim);
        line.wrap = egui::text::TextWrapping::truncate_at_width(words);
        let galley = ui.painter().layout_job(line);
        let rect = Rect::from_min_size(pos2((right - galley.size().x).max(left), bottom - t.space_4), galley.size());
        ui.painter().galley(rect.min, galley, t.form_dim);
        // Painted, and so given to a screen reader by hand.
        let shown = ui.interact(rect, response.id.with("secondary"), egui::Sense::hover());
        shown.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), text.as_str()));
        crate::scenario::publish_rect(&format!("dialog:report:{key}:secondary"), rect);
    }
    if *copy {
        // Up to the buttons, whose own tooltips say what they do, and beside the list, whose other rows
        // stay readable.
        let words = Rect::from_min_max(row.min, pos2(right, row.bottom()));
        ui.interact(words, response.id.with("whole"), egui::Sense::hover()).backing_on_hover_text_beside(row, &entry.copy_text);
    }
    let acted = buttons(ui, namespace, entry, Rect::from_min_max(pos2(row.right() - ends, row.top()), pos2(row.right(), row.top() + line)));
    crate::scenario::publish_target(&format!("dialog:row:{name}"), row);
    // The second click of a double-click does not choose again: it would put away what the first showed.
    let clicked = response.clicked() && !response.double_clicked() && !response.triple_clicked();
    RowEvents { rect: row, chosen: selected.is_some() && clicked, acted }
}
