//! Choices told by small drawings (`Accessory::Tiles`): as many across as fit, in a list of their own that scrolls. Every tile
//! is a button that the keyboard and a screen reader reach; only those in sight are drawn.

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, FontId, Painter, Pos2, Rect, ScrollArea, Sense, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::{Drawing, Tile};

use crate::ui_kit::{self as kit, BackingTooltipExt as _};

/// The least width of a tile: three across in a dialog of the usual width.
const NARROW: f32 = 70.0;
/// The height of a tile's drawing.
const PICTURE: f32 = 46.0;
/// The rows in sight, the last one half: it shows that there are more.
const ROWS: f32 = 3.5;

/// How many tiles stand side by side in `width`, and how wide each is.
fn across(width: f32, gap: f32) -> (usize, f32) {
    let columns = (((width + gap) / (NARROW + gap)).floor() as usize).max(1);
    (columns, ((width + gap) / columns as f32 - gap).max(1.0))
}

pub(super) fn show(ui: &mut egui::Ui, id: &str, tiles: &[Tile<'_>], views: &dyn Fn(usize, &mut dyn FnMut(&[Drawing])), chosen: &mut Option<usize>) {
    let t = &Tokens::get();
    let (gap, inset) = (t.space_6, t.space_4);
    let height = 3.0 * inset + PICTURE + 2.0 * t.space_14 + t.space_12;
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
            let picture = Rect::from_min_size(inner.min, vec2(inner.width(), PICTURE));
            let painter = ui.painter().with_clip_rect(picture.intersect(ui.clip_rect()));
            views(i, &mut |views| paint(&painter, picture, views));
            let below = pos2(inner.center().x, picture.bottom() + inset);
            text(ui, below, inner.width(), tile.name, (t.font_body, t.space_14, 2), t.form_ink);
            text(ui, below + vec2(0.0, 2.0 * t.space_14), inner.width(), tile.note, (t.font_small, t.space_12, 1), t.form_dim);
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

/// The views side by side in the middle of `rect`, all at one scale.
fn paint(painter: &Painter, rect: Rect, views: &[Drawing]) {
    let gap = Tokens::get().space_6;
    let boxed: Vec<_> = views.iter().filter_map(|view| Some((view, super::drawing::bounds(&view.outlines)?))).collect();
    let size = |[from, to]: [f64; 2]| (to - from) as f32;
    let wide: f32 = boxed.iter().map(|(_, [x, _])| size(*x)).sum();
    let high = boxed.iter().map(|(_, [_, y])| size(*y)).fold(0.0, f32::max);
    if boxed.is_empty() {
        return;
    }
    let between = gap * (boxed.len() - 1) as f32;
    // (one point left on each side for the outline)
    let scale = ((rect.width() - between - 2.0) / wide).min((rect.height() - 2.0) / high).max(0.0);
    let mut left = rect.center().x - (wide * scale + between) / 2.0;
    for (view, [x, y]) in boxed {
        let low = rect.center().y + size(y) * scale / 2.0;
        super::drawing::paint(painter, view, |p| pos2(left + size([x[0], p[0]]) * scale, low - size([y[0], p[1]]) * scale));
        left += size(x) * scale + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three tiles across in the usual dialog, fewer in a narrow one, and never none; together they fill the width.
    #[test]
    fn tiles_stand_three_across() {
        for (width, want) in [(240.0, 3), (222.0, 3), (180.0, 2), (100.0, 1), (20.0, 1)] {
            let (columns, wide) = across(width, 6.0);
            assert_eq!(columns, want, "{width}");
            assert!((columns as f32 * wide + (columns - 1) as f32 * 6.0 - width).abs() < 0.01, "{width}");
        }
    }

    /// Of 80 tiles only the views of the twelve in sight are asked for.
    #[test]
    fn tiles_ask_only_for_the_views_in_sight() {
        let names: Vec<String> = (0..80).map(|i| format!("part {i}")).collect();
        let asked = std::cell::RefCell::new(std::collections::BTreeSet::new());
        let mut chosen = None;
        crate::i18n::install();
        let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(240.0);
            let tiles: Vec<Tile<'_>> = names.iter().map(|name| Tile { key: name, name, note: "", selected: false }).collect();
            let views = |i: usize, show: &mut dyn FnMut(&[Drawing])| {
                asked.borrow_mut().insert(i);
                show(&[]);
            };
            show(ui, "tiles", &tiles, &views, &mut chosen);
        });
        output.textures_delta.clear();
        assert!(chosen.is_none());
        assert!((9..=15).contains(&asked.borrow().len()), "{:?}", asked.borrow());
    }
}
