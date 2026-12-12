//! Copyable, optionally selectable results in a compact table or wrapping rows.
use crate::ui_kit;
use solidcraft_ui_intent::form::Readout;

pub(super) fn show(
    ui: &mut egui::Ui,
    id: &str,
    namespace: &str,
    wrapped: bool,
    rows: &[Readout],
    chosen: &mut Option<usize>,
    hovered: &mut Option<usize>,
) {
    if wrapped {
        for (i, entry) in rows.iter().enumerate() {
            let Readout { key, name, value, selected, copy, report, flagged } = entry;
            let key = key.as_str();
            let top = ui.cursor().top();
            if let Some(active) = selected {
                if ui_kit::list_picker(ui, key, name, *active).clicked() {
                    *chosen = Some(i);
                }
                ui_kit::text(ui, value, ui_kit::Text::Report(report, *flagged));
            } else if *copy {
                ui.horizontal_top(|ui| {
                    let size = solidcraft_theme::Tokens::get().form_close_size;
                    let width = (ui.available_width() - size - ui.spacing().item_spacing.x).max(0.0);
                    ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        let text = ui_kit::text(ui, &format!("{name}  {value}"), ui_kit::Text::Report(report, *flagged));
                        crate::scenario::publish_rect(&format!("dialog:report:{key}"), text.rect);
                    });
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                    // The button's id comes from its `Ui`: each row's own.
                    let copy = ui.push_id(key, |ui| ui_kit::icon_button_at(ui, rect, "copy", solidcraft_ui_text::tr_label("Copy"))).inner;
                    crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), copy.rect);
                    if copy.clicked() {
                        ui.ctx().copy_text(value.clone());
                    }
                });
            } else {
                // a row with no value shows its name alone
                let shown = if value.is_empty() { name.clone() } else { format!("{name}  {value}") };
                let text = ui_kit::text(ui, &shown, ui_kit::Text::Report(report, *flagged));
                crate::scenario::publish_rect(&format!("dialog:report:{key}"), text.rect);
            }
            let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
            if ui.rect_contains_pointer(row) {
                *hovered = Some(i);
            }
        }
        return;
    }
    let width = rows.iter().map(|entry| ui_kit::ContentWidth::label(ui, &entry.value)).fold(ui_kit::row_height(), f32::max);
    let columns = [
        ui_kit::Column::new(solidcraft_ui_text::tr_label("Name"), 1.0).flex(),
        ui_kit::Column::new(solidcraft_ui_text::tr_label("Value"), 2.0).flex().min_content_width(width),
        ui_kit::Column::new("", 0.0).icon_only(),
    ];
    ui_kit::report_list(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", |ui, table| {
        for (i, entry) in rows.iter().enumerate() {
            let Readout { key, name, value, selected, copy, .. } = entry;
            let key = key.as_str();
            let mut clicked = false;
            let response = table.row(ui, key, selected.unwrap_or(false), |row| {
                clicked |= row.cell(|ui| ui_kit::text(ui, name, ui_kit::Text::Cell)).clicked();
                let cell = row.cell(|ui| ui_kit::text(ui, value, ui_kit::Text::Cell));
                clicked |= cell.clicked();
                crate::scenario::publish_rect(&format!("dialog:report:{key}"), cell.rect);
                row.cell(|ui| {
                    if *copy {
                        let button = ui.push_id(key, |ui| ui_kit::StageBar::icon_action(ui, "copy", solidcraft_ui_text::tr_label("Copy"))).inner;
                        crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
                        if button.clicked() {
                            ui.ctx().copy_text(value.clone());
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
                if clicked || response.clicked() {
                    *chosen = Some(i);
                }
            }
        }
    });
}
