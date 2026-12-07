//! The Drawing workspace's Insert Image tool (#19031): the app's file dialog asks for a PNG or JPEG,
//! whose frame then follows the pointer at the picture's own size, its pixels at the sheet's
//! resolution (shrunk to fit the sheet). A click places it there with `drawing.image.add`, one undo
//! step, and the tool ends. The file is checked with the drawing's own reader before anything
//! follows the pointer, so a file the drawing can't take says why at once.
use serde_json::json;
use solidcraft_engine::doc::{
    drawing::image::{ImageFile, MAX_IMAGE_BYTES},
    ids,
};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::close_panel;
use crate::{SolveApp, drawing_sheet_page::OnScreen, ui_kit};

/// The most of the sheet's width or height a picture takes on its way in.
const FIT: f64 = 0.9;

/// The picture chosen, following the pointer until a click places it.
pub(super) struct Draft {
    file: String,
    /// Its size in pixels, read from the file's header.
    pixels: [u32; 2],
}

/// Asks for the picture; the tool ends if none is chosen or the drawing can't take it.
pub(super) fn start(app: &mut SolveApp) {
    app.pick_file(tr!("ui.drawing_image_tool.files"), &["png", "jpg", "jpeg"], |app, path| {
        let Some(file) = path else {
            close_panel(app);
            return;
        };
        match pixels(&file) {
            Ok(pixels) => app.drawing_workspace.image = Some(Draft { file, pixels }),
            Err(why) => {
                close_panel(app);
                app.set_status(why, true);
            }
        }
    });
}

/// `file`'s size in pixels, as the drawing reads it: its caps (bytes, pixels) and kind are the
/// drawing's, so a file it would refuse is refused here in its words.
fn pixels(file: &str) -> Result<[u32; 2], String> {
    let bytes = solidcraft_engine::io::vfs::read(file, MAX_IMAGE_BYTES).map_err(|error| format!("{file}: {error}"))?;
    ImageFile::from_file(0, &bytes).map(|image| image.pixels).map_err(|error| format!("{file}: {error}"))
}

/// The tool's panel: what a click does, then Finish (D08).
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let finished = super::inset(ui, |ui| {
        ui_kit::text(ui, tr!("ui.drawing_image_tool.place"), ui_kit::Text::Note("ui.drawing_image_tool.place"));
        super::panels::finish_placement(ui)
    });
    if finished {
        close_panel(app);
    }
}

/// The chosen picture's frame centred on paper point `point` of sheet `sheet`, and on a click the
/// picture placed there.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, clicked: bool) {
    let Some(draft) = app.drawing_workspace.image.as_ref() else { return };
    let Some(rect) = frame(app, sheet, draft.pixels, point) else { return };
    let corners = egui::Rect::from_two_pos(at.screen(Vec2::new(rect[0], rect[1])), at.screen(Vec2::new(rect[2], rect[3])));
    painter.rect_stroke(corners, 0.0, egui::Stroke::new(1.5, Tokens::get().accent), egui::StrokeKind::Middle);
    if !clicked {
        return;
    }
    let params = json!({"sheet": ids::encode(sheet), "file": draft.file, "rect_mm": rect});
    match app.run("drawing.image.add", params) {
        Ok(_) => {
            close_panel(app);
        }
        Err(error) => app.set_status(error, true),
    }
}

/// A picture of `pixels` on sheet `sheet`, centred on `point`, as `[x0, y0, x1, y1]` on paper: its
/// pixels at the sheet's resolution, shrunk to fit [`FIT`] of the sheet when larger.
fn frame(app: &SolveApp, sheet: u64, pixels: [u32; 2], point: Vec2) -> Option<[f64; 4]> {
    let drawing = app.session.drawing("drawing.inspect").ok()?;
    let record = drawing.sheets.iter().find(|record| record.id == sheet)?;
    let dpi = Some(record.dpi).filter(|dpi| dpi.is_finite() && *dpi > 0.0)?;
    let natural = Vec2::new(f64::from(pixels[0]), f64::from(pixels[1])) * (25.4 / dpi);
    let paper = record.sheet.size_mm().ok()?;
    let fit = (FIT * paper.x / natural.x).min(FIT * paper.y / natural.y).min(1.0);
    let half = natural * (fit * 0.5);
    (half.x > 0.0 && half.y > 0.0 && half.x.is_finite() && half.y.is_finite()).then_some([
        point.x - half.x,
        point.y - half.y,
        point.x + half.x,
        point.y + half.y,
    ])
}
