//! What the Sheet Sketch button sketches on (#19046), when nothing selected says it: a click on a view
//! starts a sketch in that view, in the model's sizes, and a click beside the views starts one on
//! the sheet, in the printed sizes. With Ctrl held (Cmd on a Mac) the sheet is taken over a view
//! too. The view a click would take is lit first. The sketch tools take over from there
//! ([`crate::viewport::sheet_sketch`]).
use serde_json::json;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::SheetObject;
use solidcraft_kernel::api::record::Vec2;

use super::{Tool, close_panel, detail};
use crate::{SolveApp, ui_kit};

const COMMAND: &str = "drawing.sheet_sketch";

/// Takes the tool in hand on the sheet shown.
pub(crate) fn start(app: &mut SolveApp) {
    close_panel(app);
    app.drawing_workspace.options = Some(Tool::SheetSketch);
}

/// The tool's card: what a click does, then Finish (D08), which leaves the tool.
pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context) {
    let step = tr!("ui.drawing_sheet_sketch_tool.pick", key = &ui_kit::chord_label("Ctrl"));
    if crate::drawing_tool_panel::hint(app, ctx, "drawing:sheet_sketch", COMMAND, Tool::SheetSketch.title(), &step).is_some() {
        close_panel(app);
    }
}

/// The tool at paper point `point` of sheet `sheet`, whose objects the page drew are `objects`: the
/// view a click takes, for the page to light, or none for the sheet itself (`sheet_only`: Ctrl is
/// held). A click starts the sketch there and puts the tool away; refused, the tool stays.
pub(crate) fn on_sheet(app: &mut SolveApp, objects: &[SheetObject], sheet: u64, point: Vec2, sheet_only: bool, clicked: bool) -> Option<u64> {
    let view = if sheet_only { None } else { detail::view_at(objects, point) };
    if clicked {
        match app.run("drawing.sketch.create", json!({"owner": ids::encode(view.unwrap_or(sheet))})) {
            Ok(_) => {
                close_panel(app);
            }
            Err(error) => app.set_status(error, true),
        }
    }
    view
}
