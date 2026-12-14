//! Copyable, optionally selectable results in a compact table.
use crate::ui_kit;
use solidcraft_ui_intent::form::Readout;

pub(super) fn show(
    ui: &mut egui::Ui,
    id: &str,
    namespace: &str,
    secondary_label: Option<&str>,
    rows: &[Readout],
    chosen: &mut Option<usize>,
    hovered: &mut Option<usize>,
) {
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
    ui_kit::report_list(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", |ui, table| {
        for (i, entry) in rows.iter().enumerate() {
            let Readout { key, name, value, secondary, copy_text, selected, copy } = entry;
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
                if clicked || response.clicked() {
                    *chosen = Some(i);
                }
            }
        }
    });
}
