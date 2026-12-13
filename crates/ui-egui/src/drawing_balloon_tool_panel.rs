//! The Balloon tool's card and a placed balloon's card (#19029), on the shared drawing tool card
//! ([`crate::drawing_tool_panel`]). The tool and the balloon it edits live in
//! `drawing_workspace::balloon`; this builds only the cards' fields and actions.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::tool_form::host::{SecondaryAction, ToolActions};
use crate::tool_form::{Control, Field};
use crate::ui_kit::Action;

/// The cards' key: their window, remembered drag and scenario handles.
const CARD: &str = "drawing:balloon";
const COMMAND: &str = "drawing.balloon";

/// The tool's card while it is in hand: the edge picked (`picked`: its part's name, none before the
/// first click) in the shared selector, and what the next click does (`step`, a message id). Finish
/// puts the tool away. Whether the selector's clear was pressed, with the card's answer.
pub(crate) fn placing(app: &mut SolveApp, ctx: &egui::Context, picked: Option<&str>, step: &'static str) -> (bool, Option<Action>) {
    let (mut pick, mut clear) = (false, false);
    let title = tr!("ui.drawing_panel.balloon");
    let answer = drawing_tool_panel::placing(app, ctx, CARD, COMMAND, title, None, |_, body| {
        let edge = Control::Pick {
            label: "Edge",
            text: picked.unwrap_or(tr!("dialog.select")),
            active: picked.is_none(),
            filled: picked.is_some(),
            tip: solidcraft_ui_text::tr_by_id(step),
            clear_tip: "",
            handles: ["drawing:balloon:edge", ""],
            pick: &mut pick,
            clear: &mut clear,
        };
        body.fields(vec![Field::control("drawing:balloon:edge", edge), Field::hint(step, solidcraft_ui_text::tr_by_id(step))]);
    });
    (clear, answer)
}

/// A placed balloon's card: its number as its parts list gives it (`number`, none when it reads
/// none) and the parts list it reads (`row` into `lists`: 0 is Auto), with Cancel, Apply and OK.
pub(crate) fn editing(app: &mut SolveApp, ctx: &egui::Context, number: Option<&str>, row: &mut usize, lists: &[&str]) -> Option<Action> {
    let actions = ToolActions { secondary: Some(SecondaryAction::ApplyAndContinue("Apply")), ..ToolActions::confirm(true) };
    let card = Card { key: CARD, command: COMMAND, title: tr!("ui.drawing_panel.balloon"), actions };
    drawing_tool_panel::show(app, ctx, card, |_, body| {
        let number = number.unwrap_or(tr!("ui.drawing_panel.none"));
        body.fields(vec![
            Field::value("drawing:balloon:number", tr!("ui.drawing_panel.number"), number),
            Field::choice("drawing:balloon:parts_list", tr!("ui.drawing_browser_parts_list"), row, lists).target("drawing:balloon:parts_list"),
        ]);
    })
}
