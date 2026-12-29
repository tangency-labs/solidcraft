//! The small pictures weld-on parts are found by, one for each tile: all on one sheet, taken apart by the kind's id.

use egui::{Color32, Painter, Rect, TextureHandle, TextureOptions, pos2, vec2};

const SHEET: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/weld-on/parts.png"));
/// Pictures side by side on the sheet.
const ACROSS: usize = 6;
/// The kinds on the sheet, row by row.
const KINDS: &[&str] = &[
    "stud_fd",
    "stud_ud",
    "stud_id",
    "stud_sd",
    "stud_collar",
    "stud_collar_plain",
    "stud_fir",
    "stud_weld_end",
    "screw_weld",
    "nut_hexagon",
    "nut_hexagon_lock",
    "nut_flanged",
    "nut_square",
    "nut_round",
    "nut_round_collar",
    "nut_flange_oval",
    "nut_barrel_round",
    "nut_closed",
    "nut_tab_single",
    "nut_tab_double",
    "nut_rect",
    "nut_angle",
    "boss_thread",
    "earth_tab",
    "earth_tab_double",
    "earth_tab_135",
    "earth_tab_double_135",
    "earth_collar",
    "earth_flange",
    "earth_base",
    "boss_blind",
    "pin_insulation",
    "pin_t",
    "pin_cup",
    "pin_cup_insulated",
    "pin_nail",
    "stud_paint",
    "earth_paint",
];

#[cfg(test)]
pub(crate) fn has(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// Paints the picture of `kind` into `rect`; nothing for a kind without one.
pub(crate) fn paint(painter: &Painter, rect: Rect, kind: &str) {
    let Some(at) = KINDS.iter().position(|id| *id == kind) else { return };
    let id = egui::Id::unique("sc_weld_part_pictures");
    let sheet = painter.ctx().data(|data| data.get_temp::<TextureHandle>(id));
    let Some(sheet) = sheet.or_else(|| {
        let image = image::load_from_memory_with_format(SHEET, image::ImageFormat::Png).ok()?.into_rgba8();
        let size = [usize::try_from(image.width()).ok()?, usize::try_from(image.height()).ok()?];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
        let sheet =
            painter.ctx().load_texture("weld_part_pictures", image, TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)));
        painter.ctx().data_mut(|data| data.insert_temp(id, sheet.clone()));
        Some(sheet)
    }) else {
        return;
    };
    let one = vec2(1.0 / ACROSS as f32, 1.0 / KINDS.len().div_ceil(ACROSS) as f32);
    let from = pos2((at % ACROSS) as f32 * one.x, (at / ACROSS) as f32 * one.y);
    painter.image(sheet.id(), rect, Rect::from_min_size(from, one), Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sheet holds as many whole pictures as there are kinds, square ones.
    #[test]
    fn weld_part_pictures_fill_their_sheet() {
        let sheet = image::load_from_memory_with_format(SHEET, image::ImageFormat::Png).unwrap();
        let (wide, high) = (sheet.width() as usize, sheet.height() as usize);
        assert_eq!((wide % ACROSS, wide / ACROSS * KINDS.len().div_ceil(ACROSS)), (0, high));
    }
}
