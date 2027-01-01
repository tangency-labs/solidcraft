//! Non-editable results and additional text and color fields for tool panels.

use super::{Content, Report};
use crate::ui_kit;

const FILTER_ESCAPE: &str = "tool_form_filter_escape";

pub(crate) fn filter_claimed_escape(ctx: &egui::Context) -> bool {
    let frame = ctx.cumulative_frame_nr();
    let key = egui::Id::unique(FILTER_ESCAPE).with(ctx.viewport_id());
    ctx.data(|data| data.get_temp::<u64>(key) == Some(frame))
}

/// The Escape of this frame was a field's own: the dialog stays open.
pub(super) fn claim_escape(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    let key = egui::Id::unique(FILTER_ESCAPE).with(ctx.viewport_id());
    ctx.data_mut(|data| data.insert_temp(key, frame));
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
        Content::ActionHeading { label, action, icon, tooltip, enabled, pressed } => {
            let response = ui_kit::action_heading(ui, label, action, icon, tooltip, enabled);
            // The second click of a double-click may be on the next heading's, moved up meanwhile.
            *pressed = enabled && response.clicked() && !response.double_clicked() && !response.triple_clicked();
            *control_rect = Some(response.rect);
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
            *changed = super::adapter::changed(ui.ctx(), id) || response.changed();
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
                    claim_escape(ui.ctx());
                }
            }
            *control_rect =
                Some(ui_kit::row(ui, label, |ui| ui_kit::search_field(ui, editor_id, query, solidcraft_ui_text::tr_label(placeholder))).rect);
        }
    }
    false
}
