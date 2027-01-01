//! Choices told by small pictures (`Accessory::Tiles`), found by the tile's key: as many across as fit, in a list of their own that scrolls. Every tile
//! is a button that the keyboard and a screen reader reach; only those in sight are drawn.

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, FontId, Pos2, Rect, ScrollArea, Sense, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::Tile;

use crate::ui_kit::{self as kit, BackingTooltipExt as _};

/// The least width of a tile: four across in the dialog of weld-on parts.
const NARROW: f32 = 68.0;
/// The side of a tile's picture.
const PICTURE: f32 = 50.0;
/// The rows in sight: the largest group of parts without scrolling.
const ROWS: f32 = 4.0;

/// How many tiles stand side by side in `width`, and how wide each is.
fn across(width: f32, gap: f32) -> (usize, f32) {
    let columns = (((width + gap) / (NARROW + gap)).floor() as usize).max(1);
    (columns, ((width + gap) / columns as f32 - gap).max(1.0))
}

pub(super) fn show(ui: &mut egui::Ui, id: &str, tiles: &[Tile<'_>], chosen: &mut Option<usize>) {
    let t = &Tokens::get();
    let (gap, inset) = (t.space_6, t.space_4);
    let height = 3.0 * inset + PICTURE + 2.0 * t.space_12;
    ScrollArea::vertical().id_salt(id).max_height(ROWS * (height + gap)).show(ui, |ui| {
        let (columns, width) = across(ui.available_width(), gap);
        let rows = tiles.len().div_ceil(columns);
        let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), rows as f32 * (height + gap)), Sense::hover());
        for (i, tile) in tiles.iter().enumerate() {
            let place = vec2((i % columns) as f32 * (width + gap), (i / columns) as f32 * (height + gap));
            let rect = Rect::from_min_size(field.min + place, vec2(width, height));
            let mut cell = ui.new_child(UiBuilder::new().id_salt(tile.key).max_rect(rect));
            let look = if tile.selected { kit::Button::SmallSelected } else { kit::Button::Normal };
            let response = kit::button_at(&mut cell, tile.key, rect, "", look);
            let told = || [tile.name, tile.note].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(", ");
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), tile.selected, told()));
            if response.gained_focus() {
                response.scroll_to_me(None);
            }
            if response.clicked() {
                *chosen = Some(i);
            }
            if !ui.is_rect_visible(rect) {
                continue;
            }
            super::visible_target(ui, &format!("dialog:{id}:{}", tile.key), rect);
            let inner = rect.shrink(inset);
            let picture = Rect::from_center_size(pos2(inner.center().x, inner.top() + PICTURE / 2.0), vec2(PICTURE, PICTURE));
            crate::weld_part_pictures::paint(ui.painter(), picture, tile.key);
            text(ui, pos2(inner.center().x, picture.bottom() + inset), inner.width(), tile.name, (t.font_small, t.space_12, 2), t.form_ink);
            if response.hovered() {
                response.backing_on_hover_text(told());
            }
        }
    });
}

/// `words` centred under `top` in at most so many rows; `look` is the size of the letters, the height of a row and the rows.
fn text(ui: &egui::Ui, top: Pos2, width: f32, words: &str, look: (f32, f32, usize), ink: egui::Color32) {
    let (size, line, rows) = look;
    let format = TextFormat { font_id: FontId::proportional(size), color: ink, line_height: Some(line), ..Default::default() };
    let mut job = LayoutJob::single_section(words.to_owned(), format);
    (job.wrap.max_width, job.wrap.max_rows, job.halign) = (width, rows, Align::Center);
    let galley = ui.painter().layout_job(job);
    // (a centred galley hangs on its middle)
    ui.painter().galley(top, galley, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four tiles across in the dialog of weld-on parts, fewer in a narrow one, and never none; together they fill the width.
    #[test]
    fn tiles_stand_four_across() {
        for (width, want) in [(300.0, 4), (290.0, 4), (240.0, 3), (180.0, 2), (100.0, 1), (20.0, 1)] {
            let (columns, wide) = across(width, 6.0);
            assert_eq!(columns, want, "{width}");
            assert!((columns as f32 * wide + (columns - 1) as f32 * 6.0 - width).abs() < 0.01, "{width}");
        }
    }
}
