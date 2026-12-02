//! Non-editable results and additional text and color fields for tool panels.

use super::{Content, Report};
use crate::ui_kit;

fn report(ui: &mut egui::Ui, line: &Report) {
    match line {
        Report::Line(id, text) => {
            ui_kit::text(ui, text, ui_kit::Text::Report(id, false));
        }
        Report::Error(error) => {
            ui_kit::text(ui, error, ui_kit::Text::Error("error"));
        }
        Report::Note(id, text) => {
            ui_kit::text(ui, text, ui_kit::Text::Note(id));
        }
        Report::Section { id, label, expanded, rows } => {
            ui_kit::section(ui, id, label, *expanded, |ui| {
                for row in rows {
                    report(ui, row);
                }
            });
        }
    }
}

pub(super) fn show(ui: &mut egui::Ui, id: &str, host_id: egui::Id, control: Content<'_>, control_rect: &mut Option<egui::Rect>) -> bool {
    match control {
        Content::Disclosure { label, default_open, expanded } => {
            *expanded = ui_kit::section_with_key(ui, host_id, label, default_open, |_| ()).is_some();
        }
        Content::Caption(text) => {
            *control_rect = Some(ui_kit::text(ui, text, ui_kit::Text::Inline).rect);
        }
        Content::Note(text) => {
            *control_rect = Some(ui_kit::text(ui, text, ui_kit::Text::Note(id)).rect);
        }
        Content::Error(text) => {
            *control_rect = Some(ui_kit::text(ui, text, ui_kit::Text::Error(id)).rect);
        }
        Content::Report(rows) => {
            for row in rows {
                report(ui, row);
            }
        }
        Content::ReportSection { label, rows } => {
            ui_kit::section(ui, id, label, false, |ui| {
                for row in rows() {
                    report(ui, &row);
                }
            });
        }
        Content::Multiline { label, value, rows, limit, changed } => {
            ui_kit::text(ui, label, ui_kit::Text::Report(id, false));
            let response = ui_kit::text_area(ui, label, egui::Id::unique(id), value, rows, limit);
            *control_rect = Some(response.rect);
            *changed = response.changed();
        }
        Content::GroupedChoice { label, selected, options, headings } => {
            *control_rect = Some(ui_kit::row(ui, label, |ui| ui_kit::dropdown_grouped(ui, id, selected, options, headings)).rect);
        }
        Content::Filter { label, query, placeholder } => {
            let editor_id = host_id.with("filter_editor");
            // egui releases focus at the beginning of an Escape frame.
            if ui.memory(|memory| memory.has_focus(editor_id) || (memory.focused().is_none() && memory.had_focus_last_frame(editor_id))) {
                ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                    ui.memory_mut(|memory| memory.surrender_focus(editor_id));
                }
            }
            *control_rect =
                Some(ui_kit::row(ui, label, |ui| ui_kit::search_field(ui, editor_id, query, solidcraft_ui_text::tr_label(placeholder))).rect);
        }
        Content::TrackedText { label, value, placeholder, changed } => {
            let (entered, edited) = ui_kit::text_row(ui, label, value, placeholder);
            *changed = edited;
            return entered;
        }
        Content::Text { label, value, placeholder } => {
            return ui_kit::text_row(ui, label, value, placeholder).0;
        }
    }
    false
}
