//! Copyable, optionally selectable results in a compact table (with a narrow two-line fallback),
//! or stacked rows that wrap to the width.
use crate::ui_kit;
use solidcraft_ui_intent::form::Readout;

/// `wrapped` (asked for, not the narrow fallback): a row with no value shows its name alone.
/// `labels`: what the name, the value and the second value are, for rows whose heads tell them apart.
fn show_stacked(
    ui: &mut egui::Ui,
    namespace: &str,
    labels: Option<[&str; 3]>,
    wrapped: bool,
    rows: &[Readout],
    chosen: &mut Option<usize>,
    hovered: &mut Option<usize>,
) {
    for (i, entry) in rows.iter().enumerate() {
        let Readout { key, name, value, secondary, copy_text, selected, copy, flagged } = entry;
        let key = key.as_str();
        let name_alone = wrapped && value.is_empty();
        let [name_text, value_text] = match labels {
            Some([name_label, value_label, _]) => [format!("{name_label} {name}"), format!("{value_label}: {value}")],
            None => [name.clone(), value.clone()],
        };
        let top = ui.cursor().top();
        if let Some(active) = selected {
            if ui_kit::list_picker(ui, key, &name_text, *active).clicked() {
                *chosen = Some(i);
            }
        } else if *copy {
            ui.horizontal_top(|ui| {
                let size = solidcraft_theme::Tokens::get().form_close_size;
                let width = (ui.available_width() - size - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui_kit::text(ui, &name_text, ui_kit::Text::Report(&format!("{key}_name"), *flagged));
                });
                let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                let button = ui.push_id(key, |ui| ui_kit::icon_button_at(ui, rect, "copy", solidcraft_ui_text::tr_label("Copy"))).inner;
                crate::scenario::publish_target(&format!("{namespace}:copy:{key}"), button.rect);
                if button.clicked() {
                    ui.ctx().copy_text(copy_text.clone());
                }
            });
        } else {
            let shown = ui_kit::text(ui, &name_text, ui_kit::Text::Report(&format!("{key}_name"), *flagged));
            if name_alone {
                crate::scenario::publish_rect(&format!("dialog:report:{key}"), shown.rect);
            }
        }
        if !name_alone {
            let primary = ui_kit::text(ui, &value_text, ui_kit::Text::Report(&format!("{key}_value"), *flagged));
            crate::scenario::publish_rect(&format!("dialog:report:{key}"), primary.rect);
        }
        if let Some(text) = secondary.as_deref() {
            let labelled = labels.map(|[_, _, label]| format!("{label}: {text}"));
            let sec = ui_kit::text(ui, labelled.as_deref().unwrap_or(text), ui_kit::Text::Report(&format!("{key}_secondary"), *flagged));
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
    heads: Option<[&str; 2]>,
    secondary_label: Option<&str>,
    wrapped: bool,
    rows: &[Readout],
    chosen: &mut Option<usize>,
    hovered: &mut Option<usize>,
) {
    if wrapped {
        show_stacked(ui, namespace, None, wrapped, rows, chosen, hovered);
        return;
    }
    // A table with heads of its own is narrow (numbers): no room is kept for copy buttons it lacks.
    let copies = heads.is_none() || rows.iter().any(|entry| entry.copy);
    let [name_label, value_label] = heads.unwrap_or_else(|| [solidcraft_ui_text::tr_label("Name"), solidcraft_ui_text::tr_label("Value")]);
    let name_width = if heads.is_some() { ui_kit::ContentWidth::label(ui, name_label) } else { 0.0 };
    let primary_width = rows.iter().map(|entry| ui_kit::ContentWidth::label(ui, &entry.value)).fold(ui_kit::row_height(), f32::max);
    let mut columns = vec![
        ui_kit::Column::new(name_label, 1.0).flex().min_content_width(name_width),
        ui_kit::Column::new(value_label, 2.0).flex().min_content_width(primary_width),
    ];
    if let Some(label) = secondary_label {
        let secondary_width = rows
            .iter()
            .filter_map(|entry| entry.secondary.as_deref())
            .map(|value| ui_kit::ContentWidth::label(ui, value))
            .fold(ui_kit::ContentWidth::label(ui, label).max(ui_kit::row_height()), f32::max);
        columns.push(ui_kit::Column::new(label, 2.0).flex().min_content_width(secondary_width));
    }
    if copies {
        columns.push(ui_kit::Column::new("", 0.0).icon_only());
    }
    if secondary_label.is_some() && ui_kit::table_min_width(ui, &columns) > ui.available_width().min(ui.clip_rect().width()) {
        let labels = heads.zip(secondary_label).map(|([name, value], secondary)| [name, value, secondary]);
        show_stacked(ui, namespace, labels, wrapped, rows, chosen, hovered);
        return;
    }
    let mut body = |ui: &mut egui::Ui, table: &mut ui_kit::Table<'_>| {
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
                if !copies {
                    return;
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
    };
    if heads.is_some() {
        // Its few rows are part of the form and scroll with it: a list of its own would shrink to
        // one row in a short window.
        ui_kit::table_custom(ui, id, &columns, "", |ui, table| {
            ui.set_max_width(ui.available_width().min(ui.clip_rect().width()));
            table.headers(ui, |_, _| false);
            body(ui, table);
        });
    } else {
        ui_kit::report_list(ui, id, ui_kit::table_row_height() * 10.0, &columns, "", body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two numbers in one unit say what they are, also where the table has no room.
    #[test]
    fn stacked_rows_keep_the_heads_of_a_table() {
        let row = Readout {
            key: "pair_1".into(),
            name: "1".into(),
            value: "0.125 mm".into(),
            secondary: Some("0.250 mm".into()),
            copy_text: String::new(),
            selected: None,
            copy: false,
            flagged: false,
        };
        let shown = |heads: Option<[&str; 2]>, width: f32| {
            let mut texts = Vec::new();
            let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(width);
                show(ui, "readouts", "test", heads, Some("Without this pair"), false, std::slice::from_ref(&row), &mut None, &mut None);
            });
            output.textures_delta.clear();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    texts.push(text.galley.text().to_string());
                }
            }
            texts
        };
        let heads = Some(["Pair", "Distance"]);
        assert_eq!(shown(heads, 60.0), ["Pair 1", "Distance: 0.125 mm", "Without this pair: 0.250 mm"]);
        assert_eq!(shown(None, 60.0), ["1", "0.125 mm", "0.250 mm"]);
        assert!(shown(heads, 600.0).contains(&"0.125 mm".to_string()), "a wide table has its heads on top");
    }
}
