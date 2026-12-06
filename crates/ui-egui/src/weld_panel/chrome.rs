//! Weld header and illustrated control compositions from the shared kit.
use super::*;

/// Height of the pinned symbol row above the shared Cancel / OK bar.
pub(in crate::weld_panel) fn symbol_band_height(t: &Tokens) -> f32 {
    t.font_body * 6.0 + t.space_24
}

/// Pinned drawing canvas for the ISO/AWS symbol. Its arrow, weld contours and dimension letters
/// come from the document symbol geometry. Clicking the drawing opens Define Symbol.
pub(in crate::weld_panel) fn symbol_band(ui: &mut Ui, height: f32, state: &WeldPanelState, t: &Tokens, m: &mut Measurements) -> bool {
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    // Same fill as the Cancel / OK bar below it, and one rule on top for the whole pinned area.
    ui.painter().rect_filled(band, 0, t.dialog_footer);
    rule(ui, t, band.top());
    let rect = band.shrink2(vec2(t.space_12, t.space_8));
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return false;
    }
    let response = at_button(ui, m, rect, "symbol", "", Button::Normal).backing_on_hover_text(tr!("ui.weld.symbol_tip"));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tr!("ui.weld.symbol_tip")));
    symbol::paint(ui, rect, state, t);
    m.preview = Some(rect);
    m.define = Some(rect);
    solidcraft_ui_registry::publish_rect("weld:preview", rect);
    solidcraft_ui_registry::publish_target("weld:define_symbol", rect);
    response.clicked()
}
