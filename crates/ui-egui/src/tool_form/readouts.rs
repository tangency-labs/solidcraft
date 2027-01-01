//! Copyable, optionally selectable results in a compact table (with a narrow two-line fallback),
//! or stacked rows that wrap to the width. A row can end in a button of its own.
use crate::ui_kit::{self, BackingTooltipExt as _};
use solidcraft_ui_intent::form::Readout;

/// What the pointer did to the rows, by their index.
pub(super) struct Events<'a> {
    pub chosen: &'a mut Option<usize>,
    pub hovered: &'a mut Option<usize>,
    pub acted: &'a mut Option<usize>,
}

/// The buttons at the end of a row: its own, then Copy. `size` is the height and width of an icon.
fn trailing(ui: &mut egui::Ui, namespace: &str, i: usize, entry: &Readout, size: f32, acted: &mut Option<usize>) {
    let key = entry.key.as_str();
    if let Some(action) = &entry.action {
        let response = ui
            .push_id((key, action.key), |ui| {
                let button = |ui: &mut egui::Ui| match action.icon {
                    Some(icon) => {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                        ui_kit::icon_button_at(ui, rect, icon, &action.help)
                    }
                    None => ui_kit::button(ui, action.label.as_str(), ui_kit::Button::Small).backing_on_hover_text(&action.help),
                };
                ui.add_enabled_ui(action.enabled, button).inner.backing_on_disabled_hover_text(&action.help)
            })
            .inner;
        crate::scenario::publish_target(&format!("{namespace}:{}:{key}", action.key), response.rect);
        // One press, one action: once a row is deleted, the next one is under the pointer.
        if response.clicked() && !response.double_clicked() {
            *acted = Some(i);
        }
    }
    if entry.copy {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        let button = ui.push_id(key, |ui| ui_kit::icon_button_at(ui, rect, "copy", solidcraft_ui_text::tr_label("Copy"))).inner;
        crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
        if button.clicked() {
            ui.ctx().copy_text(entry.copy_text.clone());
        }
    }
}

/// How wide [`trailing`] draws `entry`'s buttons.
fn trailing_width(ui: &egui::Ui, entry: &Readout, size: f32) -> f32 {
    let action = entry.action.as_ref().map(|a| if a.icon.is_some() { size } else { ui_kit::ContentWidth::button(ui, &a.label) });
    let copy = entry.copy.then_some(size);
    let both = action.is_some() && copy.is_some();
    action.unwrap_or_default() + copy.unwrap_or_default() + if both { ui.spacing().item_spacing.x } else { 0.0 }
}

/// The line under a row that says why it is as it is.
fn note(ui: &mut egui::Ui, entry: &Readout) {
    let Some(text) = &entry.note else { return };
    let key = format!("{}_note", entry.key);
    ui_kit::text(ui, text, if entry.flagged { ui_kit::Text::Report(&key, true) } else { ui_kit::Text::Note(&key) });
}

/// `wrapped` (asked for, not the narrow fallback): a row with no value shows its name alone, as one
/// line even when it can be chosen.
fn show_stacked(ui: &mut egui::Ui, namespace: &str, wrapped: bool, rows: &[Readout], events: &mut Events<'_>) {
    let size = solidcraft_theme::Tokens::get().form_close_size;
    for (i, entry) in rows.iter().enumerate() {
        let Readout { key, name, value, secondary, selected, flagged, .. } = entry;
        let key = key.as_str();
        let name_alone = wrapped && value.is_empty();
        let top = ui.cursor().top();
        let mut head = |ui: &mut egui::Ui| match selected {
            Some(active) => {
                let picker = if name_alone { ui_kit::line_picker } else { ui_kit::list_picker };
                let response = picker(ui, key, name, *active);
                // The second click of a double-click marks a word; it does not choose again.
                if response.clicked() && !response.double_clicked() && !response.triple_clicked() {
                    *events.chosen = Some(i);
                }
            }
            None => {
                let shown = ui_kit::text(ui, name, ui_kit::Text::Report(&format!("{key}_name"), *flagged));
                if name_alone {
                    crate::scenario::publish_rect(&format!("dialog:report:{key}"), shown.rect);
                }
            }
        };
        let buttons = trailing_width(ui, entry, size);
        if buttons > 0.0 {
            ui.horizontal_top(|ui| {
                let width = (ui.available_width() - buttons - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_width(width);
                    head(ui);
                });
                trailing(ui, namespace, i, entry, size, events.acted);
            });
        } else {
            head(ui);
        }
        if !name_alone {
            let primary = ui_kit::text(ui, value, ui_kit::Text::Report(&format!("{key}_value"), *flagged));
            crate::scenario::publish_rect(&format!("dialog:report:{key}"), primary.rect);
        }
        if let Some(text) = secondary.as_deref() {
            let sec = ui_kit::text(ui, text, ui_kit::Text::Report(&format!("{key}_secondary"), *flagged));
            crate::scenario::publish_rect(&format!("dialog:report:{key}:secondary"), sec.rect);
        }
        note(ui, entry);
        let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
        crate::scenario::publish_target(&format!("dialog:row:{name}"), row);
        if ui.rect_contains_pointer(row) {
            *events.hovered = Some(i);
        }
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    id: &str,
    namespace: &str,
    secondary_label: Option<&str>,
    wrapped: bool,
    rows: &[Readout],
    events: &mut Events<'_>,
) {
    if wrapped {
        show_stacked(ui, namespace, wrapped, rows, events);
        return;
    }
    let primary_width = rows.iter().map(|entry| ui_kit::ContentWidth::label(ui, &entry.value)).fold(ui_kit::row_height(), f32::max);
    let value_label = solidcraft_ui_text::tr_label("Value");
    // With a button on its rows, the value takes no more room than it needs and leaves the rest to
    // the name, which tells the rows apart.
    let value_column = if secondary_label.is_none() && rows.iter().any(|entry| entry.action.is_some()) {
        ui_kit::Column::new(value_label, 0.0).min_content_width(primary_width.max(ui_kit::ContentWidth::label(ui, value_label)))
    } else {
        ui_kit::Column::new(value_label, 2.0).flex().min_content_width(primary_width)
    };
    let mut columns = vec![ui_kit::Column::new(solidcraft_ui_text::tr_label("Name"), 1.0).flex(), value_column];
    if let Some(label) = secondary_label {
        let secondary_width = rows
            .iter()
            .filter_map(|entry| entry.secondary.as_deref())
            .map(|value| ui_kit::ContentWidth::label(ui, value))
            .fold(ui_kit::ContentWidth::label(ui, label).max(ui_kit::row_height()), f32::max);
        columns.push(ui_kit::Column::new(label, 2.0).flex().min_content_width(secondary_width));
    }
    let size = ui_kit::row_height() - solidcraft_theme::Tokens::get().space_2;
    let buttons = rows.iter().map(|entry| trailing_width(ui, entry, size)).fold(0.0, f32::max);
    columns.push(ui_kit::Column::new("", 0.0).icon_only().min_content_width(buttons));
    if secondary_label.is_some() && ui_kit::table_min_width(ui, &columns) > ui.available_width().min(ui.clip_rect().width()) {
        show_stacked(ui, namespace, wrapped, rows, events);
        return;
    }
    ui_kit::report_list_in_form(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", |ui, table| {
        for (i, entry) in rows.iter().enumerate() {
            // a flagged row is drawn in the error colour only when stacked (`wrapped`), and its note
            let Readout { key, name, value, secondary, selected, .. } = entry;
            let key = key.as_str();
            let mut clicked = false;
            let response = table.row(ui, key, selected.unwrap_or(false), |row| {
                clicked |= row.cell(|ui| ui_kit::text(ui, name, ui_kit::Text::Cell)).clicked();
                let cell = row.cell(|ui| ui_kit::text(ui, value, ui_kit::Text::Cell));
                clicked |= cell.clicked();
                crate::scenario::publish_rect(&format!("dialog:report:{key}"), cell.rect);
                if secondary_label.is_some() {
                    if let Some(text) = secondary.as_deref() {
                        let secondary_cell = row.cell(|ui| ui_kit::text(ui, text, ui_kit::Text::Cell));
                        clicked |= secondary_cell.clicked();
                        crate::scenario::publish_rect(&format!("dialog:report:{key}:secondary"), secondary_cell.rect);
                    } else {
                        row.cell(|_| {});
                    }
                }
                row.cell(|ui| trailing(ui, namespace, i, entry, size, events.acted));
            });
            crate::scenario::publish_target(&format!("dialog:row:{name}"), response.rect);
            if ui.rect_contains_pointer(response.rect) {
                *events.hovered = Some(i);
            }
            if selected.is_some() {
                crate::scenario::publish_target(&format!("dialog:list:{key}"), response.rect);
                if clicked || response.clicked() {
                    *events.chosen = Some(i);
                }
            }
            if entry.note.is_some() {
                ui_kit::Table::row_note(ui, |ui| note(ui, entry));
            }
        }
    });
}
