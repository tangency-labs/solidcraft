//! The Center Mark tool's card (#38838), on the shared drawing tool card
//! ([`crate::drawing_tool_panel`]). The tool lives in `drawing_workspace::centre_mark`; this builds
//! only the card's fields.

use solidcraft_ui_text::tr_by_id;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel;
use crate::tool_form::Field;
use crate::ui_kit::Action;

/// The card's key: its window, its remembered drag and its scenario handles.
const CARD: &str = "drawing:centre_mark";
const COMMAND: &str = "drawing.centre_mark";

/// The tool's card while it is in hand: what the next click does, and whether a click on a slot's
/// round end marks the whole slot (`slots`). While it aligns marks it only asks for the edge
/// (`align`, a message id). It ends with Finish, which puts the tool away.
pub(crate) fn placing(app: &mut SolveApp, ctx: &egui::Context, align: Option<&'static str>, slots: &mut bool) -> Option<Action> {
    let title = tr!("ui.drawing_panel.center_mark");
    if let Some(step) = align {
        return drawing_tool_panel::hint(app, ctx, CARD, COMMAND, title, step);
    }
    drawing_tool_panel::placing(app, ctx, CARD, COMMAND, title, None, |_, body| {
        let step = "ui.drawing_centre_mark_tool.pick";
        body.fields(vec![
            Field::hint(step, tr_by_id(step)),
            Field::toggle("centre_mark_slots", tr_by_id("ui.drawing_centre_mark_tool.slots"), slots),
        ]);
    })
}
