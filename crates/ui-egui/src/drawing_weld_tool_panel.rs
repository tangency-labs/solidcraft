//! The Weld tool's card and a placed weld symbol's card (W50, #24180), on the shared drawing tool
//! card ([`crate::drawing_tool_panel`]). The tool and the symbol it shows live in
//! `drawing_workspace::weld`; this builds only the cards' fields and actions.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::tool_form::host::ToolActions;
use crate::tool_form::{Control, Field};
use crate::ui_kit::Action;

/// The cards' key: their window, remembered drag and scenario handles.
const CARD: &str = "drawing:weld";
const COMMAND: &str = "drawing.weld";

/// The tool's card while it is in hand: the weld picked (`picked`: its name, none before the first
/// click) in the shared selector, and what the next click does (`step`, a message id). Finish puts
/// the tool away. Whether the selector's clear was pressed, with the card's answer.
pub(crate) fn placing(app: &mut SolveApp, ctx: &egui::Context, picked: Option<&str>, step: &'static str) -> (bool, Option<Action>) {
    let (mut pick, mut clear) = (false, false);
    let title = tr!("ui.drawing_panel.weld");
    let answer = drawing_tool_panel::placing(app, ctx, CARD, COMMAND, title, None, |_, body| {
        let weld = Control::Pick {
            label: tr!("ui.drawing_weld.weld"),
            text: picked.unwrap_or(tr!("dialog.select")),
            active: picked.is_none(),
            filled: picked.is_some(),
            tip: solidcraft_ui_text::tr_by_id(step),
            clear_tip: "",
            handles: ["drawing:weld:weld", ""],
            pick: &mut pick,
            clear: &mut clear,
        };
        body.fields(vec![Field::control("drawing:weld:weld", weld), Field::hint(step, solidcraft_ui_text::tr_by_id(step))]);
    });
    (clear, answer)
}

/// A placed symbol's card: its weld's name (`name`, none when its weld is gone) and where it stands
/// (`status`: drawn, or why it has no leader), with OK.
pub(crate) fn editing(app: &mut SolveApp, ctx: &egui::Context, name: Option<&str>, status: Option<&str>) -> Option<Action> {
    let card = Card { key: CARD, command: COMMAND, title: tr!("ui.drawing_panel.weld"), actions: ToolActions::confirm(true) };
    drawing_tool_panel::show(app, ctx, card, |_, body| {
        body.fields(vec![
            Field::value("drawing:weld:name", tr!("ui.drawing_weld.weld"), name.unwrap_or(tr!("ui.drawing_panel.none"))),
            Field::value("drawing:weld:status", tr!("ui.drawing_weld.status"), status.unwrap_or("")),
        ]);
    })
}
