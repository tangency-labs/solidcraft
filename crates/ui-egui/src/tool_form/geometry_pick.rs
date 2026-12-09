//! One field for geometry picked in the viewport, including the optional chain and item list.
use crate::ui_kit::{self as kit, BackingTooltipExt as _};
use solidcraft_panel_layout::form::{GeometryPick, PickOutcome};

/// The same accessible selection status for ordinary and inline geometry pickers.
pub(super) fn selection_chip(ui: &mut egui::Ui, label: &str, text: &str, state: kit::Selection, enabled: bool) -> egui::Response {
    let chip = ui.add_enabled_ui(enabled, |ui| kit::selection_field(ui, text, state)).inner;
    chip.widget_info(|| {
        let name = if label.is_empty() { text } else { solidcraft_ui_text::tr_label(label) };
        let mut info = egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && enabled, name);
        info.current_text_value = Some(text.to_owned());
        info
    });
    chip
}

pub(super) fn show(ui: &mut egui::Ui, id: &str, pick: &GeometryPick<'_>, out: &mut PickOutcome) {
    let t = solidcraft_theme::Tokens::get();
    out.shown = true;
    kit::row(ui, pick.label, |ui| {
        ui.horizontal(|ui| {
            let chip = selection_chip(ui, pick.label, pick.prompt, kit::Selection { active: pick.active, filled: pick.filled }, pick.available)
                .backing_on_hover_text(pick.help);
            let chip_rect = chip.rect;
            out.activate = chip.clicked();
            out.chip_hovered = chip.hovered();
            if pick.clearable {
                let square = egui::Vec2::splat(t.space_24);
                let rect = egui::Rect::from_center_size(egui::pos2(chip_rect.right() - square.x / 2.0, chip_rect.center().y), square);
                let clear = kit::icon_button_at(ui, rect, "close", "Clear the selection");
                crate::scenario::publish_handle(&format!("dialog:clear:{}", pick.label), clear.rect.center());
                out.clear = clear.clicked();
                if let Some(open) = pick.expanded {
                    let at = rect.translate(egui::vec2(-square.x, 0.0));
                    let tip = solidcraft_ui_text::tr_label(if open { "Hide the picked items" } else { "Show the picked items" });
                    let toggle = kit::disclosure_button_at(ui, at, open, tip);
                    crate::scenario::publish_handle(&format!("dialog:list_toggle:{}", pick.label), toggle.rect.center());
                    out.toggle = toggle.clicked();
                }
            }
        })
    });
    if let Some(before) = pick.chain {
        let mut ticked = before;
        kit::row(ui, "", |ui| kit::checkbox_grid(ui, &mut [("Tangent Chain", &mut ticked)], 1));
        if ticked != before {
            out.chain = Some(ticked);
        }
    }
    if let Some(list) = &pick.listed {
        egui::ScrollArea::vertical().id_salt(id).max_height(t.control_height * 6.5).show_rows(ui, kit::row_height(), list.count, |ui, visible| {
            for index in visible {
                let key = format!("{}:{index}", pick.label);
                // A saved pick that finds nothing any more reads in the error colour (#26245).
                let ink = if index < list.missing { t.form_error } else { t.form_ink };
                // A row with a turn of its own (a Frame Member's path line) shows it, and how to turn it.
                let row = match list.turn.and_then(|turn| turn(index)) {
                    Some(degrees) => {
                        let (row, turned) = kit::list_row_turned(ui, &key, &(list.label)(index), ink, degrees);
                        if let Some(degrees) = turned {
                            out.turned = Some((index, degrees));
                        }
                        row
                    }
                    None => match list.flip.and_then(|flip| flip(index)) {
                        Some(flipped) => {
                            let tip = tr!("ui.chamfer_flip_edge_tip");
                            let (row, clicked) = kit::list_row_flipped(ui, &key, &(list.label)(index), ink, flipped, tip);
                            if clicked {
                                out.flipped = Some(index);
                            }
                            row
                        }
                        None => kit::list_row_inked(ui, &key, &(list.label)(index), ink),
                    },
                };
                if row.hovered() {
                    out.hovered = Some(index);
                }
                if row.clicked() {
                    out.removed = Some(index);
                }
            }
        });
    }
}
