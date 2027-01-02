//! The Drawing workspace's Insert Image tool (#19031): the app's file dialog asks for a PNG or JPEG,
//! whose frame then follows the pointer at the picture's own size, its pixels at the sheet's
//! resolution (shrunk to fit the sheet). A click places it there with `drawing.image.add`, one undo
//! step, and the tool ends. The file is checked with the drawing's own reader before anything
//! follows the pointer, so a file the drawing can't take says why at once. Calibrate Image uses
//! the same tool on a placed picture, taking two points on it and their distance on paper.
use serde_json::json;
use solidcraft_engine::doc::{
    drawing::image::{ImageFile, MAX_IMAGE_BYTES, SheetImage},
    ids,
};
use solidcraft_engine::geom::{Aabb2, Vec2Geom as _};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::{Tool, active_sheet, close_panel, prepare_editor};
use crate::{SolveApp, drawing_sheet_page::OnScreen, drawing_tool_panel, ui_kit::Action};

/// The most of the sheet's width or height a picture takes on its way in.
const FIT: f64 = 0.9;

const CALIBRATE: &str = "drawing.image.calibrate";

pub(super) enum Draft {
    /// The chosen file and its size in pixels, following the pointer until a click places it.
    Place {
        file: String,
        pixels: [u32; 2],
    },
    Calibrate(Calibration),
}

/// Only the final OK changes the drawing. Keep the placement the picks refer to so that
/// switching sheets or undoing a move cannot apply them to another rectangle.
pub(super) struct Calibration {
    owner: (u64, u64),
    place: SheetImage,
    first: Option<Vec2>,
    second: Option<Vec2>,
    distance: String,
}

/// Calibrate Image on the sheet's right-click menu.
pub(crate) fn calibrate(app: &mut SolveApp, image: u64) {
    let Ok(drawing) = app.session.drawing(CALIBRATE) else { return };
    let Some(place) = drawing.sheet_images.by_id(image).cloned() else { return };
    let owner = (app.session.uid, drawing.id);
    if active_sheet(app) != Some(place.sheet) || !prepare_editor(app, CALIBRATE) {
        return;
    }
    close_panel(app);
    app.drawing_workspace.options = Some(Tool::Image);
    app.drawing_workspace.image = Some(Draft::Calibrate(Calibration { owner, place, first: None, second: None, distance: String::new() }));
}

/// Asks for the picture; the tool ends if none is chosen or the drawing can't take it.
pub(super) fn start(app: &mut SolveApp) {
    app.pick_file(tr!("ui.drawing_image_tool.files"), &["png", "jpg", "jpeg"], |app, path| {
        let Some(file) = path else {
            close_panel(app);
            return;
        };
        match pixels(&file) {
            Ok(pixels) => app.drawing_workspace.image = Some(Draft::Place { file, pixels }),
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

/// The tool's card: what a click does, then Finish (D08).
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    if matches!(app.drawing_workspace.image, Some(Draft::Calibrate(_)))
        && let Some(Draft::Calibrate(mut draft)) = app.drawing_workspace.image.take()
    {
        let current = app
            .session
            .drawing(CALIBRATE)
            .is_ok_and(|d| (app.session.uid, d.id) == draft.owner && d.sheet_images.by_id(draft.place.id) == Some(&draft.place));
        if !current || active_sheet(app) != Some(draft.place.sheet) {
            close_panel(app);
            return;
        }
        let step = match (draft.first, draft.second) {
            (None, _) => Some(tr!("ui.drawing_image_tool.anchor")),
            (_, None) => Some(tr!("ui.drawing_image_tool.second")),
            _ => None,
        };
        let distance = |text: &str| super::parts_list::millimetres(text).ok().filter(|d| *d > 0.0);
        let valid = step.is_none() && distance(&draft.distance).is_some();
        let answer = drawing_tool_panel::calibrate_image(app, ctx, step, &mut draft.distance, valid);
        if answer == Some(Action::Cancel) {
            close_panel(app);
            return;
        }
        if answer == Some(Action::Ok)
            && let (Some(a), Some(b), Some(mm)) = (draft.first, draft.second, distance(&draft.distance))
        {
            let params = json!({"image": ids::encode(draft.place.id), "a_mm": [a.x, a.y], "b_mm": [b.x, b.y], "distance_mm": mm});
            match app.run(CALIBRATE, params) {
                Ok(_) => {
                    close_panel(app);
                    return;
                }
                Err(error) => app.set_status(error, true),
            }
        }
        app.drawing_workspace.image = Some(Draft::Calibrate(draft));
        return;
    }
    let title = tr!("ui.drawing_panel.image");
    if drawing_tool_panel::hint(app, ctx, "drawing:image", "drawing.image", title, "ui.drawing_image_tool.place").is_some() {
        close_panel(app);
    }
}

/// The chosen picture's frame centred on paper point `point` of sheet `sheet`, and on a click the
/// picture placed there.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Option<Vec2>, clicked: bool) {
    if let Some(Draft::Calibrate(draft)) = app.drawing_workspace.image.as_mut() {
        if draft.place.sheet != sheet {
            return;
        }
        let rect = solidcraft_engine::drawing_pictures::rect(&draft.place);
        let stroke = egui::Stroke::new(1.5, Tokens::get().accent);
        painter.rect_stroke(egui::Rect::from_two_pos(at.screen(rect.min), at.screen(rect.max)), 0.0, stroke, egui::StrokeKind::Middle);
        let here = point.filter(|p| rect.contains(*p));
        if clicked && let Some(p) = here {
            match draft.first {
                None => draft.first = Some(p),
                Some(a) if a.dist(p) > solidcraft_engine::geom::EPS => draft.second = Some(p),
                _ => {}
            }
        }
        if let Some(a) = draft.first {
            painter.circle_filled(at.screen(a), 3.0, stroke.color);
            if let Some(b) = draft.second.or(here) {
                painter.line_segment([at.screen(a), at.screen(b)], stroke);
                painter.circle_filled(at.screen(b), 3.0, stroke.color);
            }
        }
        return;
    }
    let (Some(Draft::Place { file, pixels }), Some(point)) = (app.drawing_workspace.image.as_ref(), point) else { return };
    let Some(rect) = frame(app, sheet, *pixels, point) else { return };
    let corners = egui::Rect::from_two_pos(at.screen(Vec2::new(rect[0], rect[1])), at.screen(Vec2::new(rect[2], rect[3])));
    painter.rect_stroke(corners, 0.0, egui::Stroke::new(1.5, Tokens::get().accent), egui::StrokeKind::Middle);
    if !clicked {
        return;
    }
    let params = json!({"sheet": ids::encode(sheet), "file": file, "rect_mm": rect});
    match app.run("drawing.image.add", params) {
        Ok(_) => {
            close_panel(app);
        }
        Err(error) => super::say_refused(app, "drawing.image.add", &error),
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
    let b = Aabb2::centred_within(point, natural, paper * FIT)?;
    Some([b.min.x, b.min.y, b.max.x, b.max.y])
}
