//! The one continuity picker (`solidcraft_panel_layout::continuity`, re-exported here): its table
//! of levels, "Position (G0)" to "Smooth curvature change (G4)", and its portable form fields,
//! plus the desktop row and the hover text in the user's language. A tool body builds its field
//! with `solidcraft_panel_layout::continuity::field`; a panel drawn straight into a `Ui` uses
//! [`row_ui`].

pub use solidcraft_panel_layout::continuity::*;

/// The hover text of `levels` in the user's language, with a feature's own `note` after it.
pub fn help(levels: Levels, note: Option<&str>) -> String {
    levels.help(|id| solidcraft_ui_text::tr_by_id(id).to_string(), note)
}

/// The continuity choice as a plain form row, for a panel drawn straight into a `Ui` (a sketch
/// tool's options): the same labels and hover text as [`field`]. Returns the row's response, for
/// its place on screen; its `changed()` says whether the level changed. Tokens: `row, dropdown`.
pub fn row_ui(ui: &mut egui::Ui, label: &str, id: &str, level: &mut usize, levels: Levels) -> egui::Response {
    use crate::BackingTooltipExt;
    let labels: Vec<&str> = levels.labels().iter().map(|label| solidcraft_ui_text::tr_label(label)).collect();
    let mut index = levels.index(*level);
    let before = index;
    let mut response = crate::choice_row(ui, label, id, &mut index, &labels).backing_on_hover_text(help(levels, None));
    *level = levels.at(index);
    if index != before {
        response.mark_changed();
    }
    response
}
