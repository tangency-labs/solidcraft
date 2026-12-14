//! Weld header and illustrated control compositions from the shared kit.
use super::*;

/// Height of the pinned symbol row above the shared Cancel / OK bar.
pub(in crate::weld_panel) fn symbol_band_height(t: &Tokens) -> f32 {
    t.font_body * 6.0 + t.space_24
}

/// Pinned drawing canvas for the ISO/AWS symbol. Its arrow, weld contours and dimension letters
/// come from the document symbol geometry. Clicking the drawing opens Define Symbol; a saved weld
/// also gets a small reset button inside it, bottom middle (W17). Returns (drawing clicked, reset
/// clicked).
pub(in crate::weld_panel) fn symbol_band(ui: &mut Ui, height: f32, state: &WeldPanelState, t: &Tokens, m: &mut Measurements) -> (bool, bool) {
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    // Same fill as the Cancel / OK bar below it, and one rule on top for the whole pinned area.
    ui.painter().rect_filled(band, 0, t.dialog_footer);
    rule(ui, t, band.top());
    let rect = band.shrink2(vec2(t.space_12, t.space_8));
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return (false, false);
    }
    let response = at_button(ui, m, rect, "symbol", "", Button::Normal).backing_on_hover_text(tr!("ui.weld.symbol_tip"));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tr!("ui.weld.symbol_tip")));
    // the reset button sits inside the drawing's button, so the drawing keeps clear of its row
    let label = "Reset weld symbol position";
    let row = t.control_height * 0.6;
    let mut drawing = rect;
    if state.editing {
        drawing.max.y -= row + t.space_4;
    }
    if drawing.height() > 0.0 {
        symbol::paint(ui, drawing, state, t);
    }
    let mut reset = false;
    if state.editing {
        // egui's small button keeps body-size text and only drops its vertical padding
        let font = egui::TextStyle::Body.resolve(ui.style());
        let text = ui.painter().layout_no_wrap(label.to_owned(), font, egui::Color32::PLACEHOLDER).size().x;
        let width = (text + 2.0 * (ui.spacing().button_padding.x + t.space_8)).min(rect.width());
        let at = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - t.space_4 - row / 2.0), vec2(width, row));
        // added after the drawing's button, so it is on top and takes its own clicks
        reset = at_button(ui, m, at, "symbol_place_reset", label, Button::Small)
            .backing_on_hover_text("Put the symbol on the model back where it starts")
            .clicked();
    }
    m.preview = Some(rect);
    m.define = Some(rect);
    solidcraft_ui_registry::publish_rect("weld:preview", rect);
    solidcraft_ui_registry::publish_target("weld:define_symbol", rect);
    (response.clicked() && !reset, reset)
}
