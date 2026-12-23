//! Non-editable results and additional text and color fields for tool panels.

use super::{Content, Report};
use crate::ui_kit;

const FILTER_ESCAPE: &str = "tool_form_filter_escape";

pub(crate) fn filter_claimed_escape(ctx: &egui::Context) -> bool {
    let frame = ctx.cumulative_frame_nr();
    let key = egui::Id::unique(FILTER_ESCAPE).with(ctx.viewport_id());
    ctx.data(|data| data.get_temp::<u64>(key) == Some(frame))
}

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
        Content::Divider => ui_kit::divider(ui, id),
        Content::Heading(label) => {
            ui_kit::section_heading(ui, label);
        }
        Content::ReadOnly(text) => {
            ui_kit::read_only_text(ui, text);
        }
        Content::Link { label, url } => {
            let size = solidcraft_theme::Tokens::get().font_small;
            *control_rect = Some(ui_kit::row(ui, "", |ui| ui.hyperlink_to(egui::RichText::new(label).size(size), url)).rect);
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
        Content::AvailableChoice { label, selected, options } => {
            let current = options.get(*selected).map_or("", |(_, label, _)| *label);
            *control_rect = Some(
                ui_kit::row(ui, label, |ui| {
                    ui_kit::dropdown_menu(ui, id, current, |ui| {
                        for (index, &(key, label, unavailable)) in options.iter().enumerate() {
                            let text = unavailable.map_or_else(|| label.to_owned(), |reason| format!("{label} ({reason})"));
                            let response =
                                ui.add_enabled_ui(unavailable.is_none(), |ui| ui_kit::list_picker(ui, key, &text, *selected == index)).inner;
                            if response.clicked() {
                                *selected = index;
                            }
                        }
                    })
                })
                .rect,
            );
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
                    let frame = ui.ctx().cumulative_frame_nr();
                    let key = egui::Id::unique(FILTER_ESCAPE).with(ui.ctx().viewport_id());
                    ui.ctx().data_mut(|data| data.insert_temp(key, frame));
                }
            }
            *control_rect =
                Some(ui_kit::row(ui, label, |ui| ui_kit::search_field(ui, editor_id, query, solidcraft_ui_text::tr_label(placeholder))).rect);
        }
    }
    false
}
