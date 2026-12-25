//! Copyable, optionally selectable results in a compact table (with a narrow two-line fallback),
//! or stacked rows that wrap to the width.
use crate::ui_kit;
use solidcraft_ui_intent::form::Readout;

/// The second click of a double-click marks a word, or does nothing: it does not choose a row again,
/// which would put away what the first one showed.
fn clicked_again(ui: &egui::Ui) -> bool {
    let button = egui::PointerButton::Primary;
    ui.input(|i| i.pointer.button_double_clicked(button) || i.pointer.button_triple_clicked(button))
}

/// `wrapped` (asked for, not the narrow fallback): a row with no value shows its name alone, as one
/// line even when it can be chosen.
fn show_stacked(ui: &mut egui::Ui, namespace: &str, wrapped: bool, rows: &[Readout], chosen: &mut Option<usize>, hovered: &mut Option<usize>) {
    for (i, entry) in rows.iter().enumerate() {
        let Readout { key, name, value, secondary, copy_text, selected, copy, flagged } = entry;
        let key = key.as_str();
        let name_alone = wrapped && value.is_empty();
        let top = ui.cursor().top();
        if let Some(active) = selected {
            let picker = if name_alone { ui_kit::line_picker } else { ui_kit::list_picker };
            if picker(ui, key, name, *active).clicked() && !clicked_again(ui) {
                *chosen = Some(i);
            }
        } else if *copy {
            ui.horizontal_top(|ui| {
                let size = solidcraft_theme::Tokens::get().form_close_size;
                let width = (ui.available_width() - size - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui_kit::text(ui, name, ui_kit::Text::Report(&format!("{key}_name"), *flagged));
                });
                let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                let button = ui.push_id(key, |ui| ui_kit::icon_button_at(ui, rect, "copy", solidcraft_ui_text::tr_label("Copy"))).inner;
                crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
                if button.clicked() {
                    ui.ctx().copy_text(copy_text.clone());
                }
            });
        } else {
            let shown = ui_kit::text(ui, name, ui_kit::Text::Report(&format!("{key}_name"), *flagged));
            if name_alone {
                crate::scenario::publish_rect(&format!("dialog:report:{key}"), shown.rect);
            }
        }
        if !name_alone {
            let primary = ui_kit::text(ui, value, ui_kit::Text::Report(&format!("{key}_value"), *flagged));
            crate::scenario::publish_rect(&format!("dialog:report:{key}"), primary.rect);
        }
        if let Some(text) = secondary.as_deref() {
            let sec = ui_kit::text(ui, text, ui_kit::Text::Report(&format!("{key}_secondary"), *flagged));
            crate::scenario::publish_rect(&format!("dialog:report:{key}:secondary"), sec.rect);
        }
        let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
        crate::scenario::publish_target(&format!("dialog:row:{name}"), row);
        if ui.rect_contains_pointer(row) {
            *hovered = Some(i);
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
    chosen: &mut Option<usize>,
    hovered: &mut Option<usize>,
) {
    if wrapped {
        show_stacked(ui, namespace, wrapped, rows, chosen, hovered);
        return;
    }
    let primary_width = rows.iter().map(|entry| ui_kit::ContentWidth::label(ui, &entry.value)).fold(ui_kit::row_height(), f32::max);
    let mut columns = vec![
        ui_kit::Column::new(solidcraft_ui_text::tr_label("Name"), 1.0).flex(),
        ui_kit::Column::new(solidcraft_ui_text::tr_label("Value"), 2.0).flex().min_content_width(primary_width),
    ];
    if let Some(label) = secondary_label {
        let secondary_width = rows
            .iter()
            .filter_map(|entry| entry.secondary.as_deref())
            .map(|value| ui_kit::ContentWidth::label(ui, value))
            .fold(ui_kit::ContentWidth::label(ui, label).max(ui_kit::row_height()), f32::max);
        columns.push(ui_kit::Column::new(label, 2.0).flex().min_content_width(secondary_width));
    }
    columns.push(ui_kit::Column::new("", 0.0).icon_only());
    if secondary_label.is_some() && ui_kit::table_min_width(ui, &columns) > ui.available_width().min(ui.clip_rect().width()) {
        show_stacked(ui, namespace, wrapped, rows, chosen, hovered);
        return;
    }
    // The names are read whole where the values leave room for them.
    let names = rows.iter().map(|entry| ui_kit::ContentWidth::label(ui, &entry.name)).fold(0.0, f32::max);
    let spare = (ui.available_width().min(ui.clip_rect().width()) - ui_kit::table_min_width(ui, &columns)).max(0.0);
    if let Some(name) = columns.first_mut() {
        *name = ui_kit::Column::new(solidcraft_ui_text::tr_label("Name"), 1.0)
            .flex()
            .min_content_width(names.min(solidcraft_theme::Tokens::get().control_height + spare));
    }
    ui_kit::report_list(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", |ui, table| {
        for (i, entry) in rows.iter().enumerate() {
            // a flagged row is drawn in the error colour only when stacked (`wrapped`)
            let Readout { key, name, value, secondary, copy_text, selected, copy, flagged: _ } = entry;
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
                row.cell(|ui| {
                    if *copy {
                        let button = ui.push_id(key, |ui| ui_kit::StageBar::icon_action(ui, "copy", solidcraft_ui_text::tr_label("Copy"))).inner;
                        crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
                        if button.clicked() {
                            ui.ctx().copy_text(copy_text.clone());
                        }
                    }
                });
            });
            crate::scenario::publish_target(&format!("dialog:row:{name}"), response.rect);
            if ui.rect_contains_pointer(response.rect) {
                *hovered = Some(i);
            }
            if selected.is_some() {
                crate::scenario::publish_target(&format!("dialog:list:{key}"), response.rect);
                if (clicked || response.clicked()) && !clicked_again(ui) {
                    *chosen = Some(i);
                }
            }
        }
    });
}
