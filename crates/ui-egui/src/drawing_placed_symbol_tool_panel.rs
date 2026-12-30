//! A placed symbol's card (#32740), on the shared drawing tool card ([`crate::drawing_tool_panel`]).
//! The placement it edits lives in `drawing_workspace::placed_symbol`; this builds only the card's
//! fields and actions.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::drawing_workspace::placed_symbol::Fields;
use crate::tool_form::Field;
use crate::tool_form::host::ToolActions;
use crate::ui_kit::Action;

/// The card's key: its window, remembered drag and scenario handles.
const CARD: &str = "drawing:placed_symbol";
/// The command whose icon heads the card.
const COMMAND: &str = "drawing.symbol.placed.edit";

/// The card of a placement of symbol `name`: the scale, the angle in degrees and the answer to each
/// prompt typed (`typed`), with Cancel and OK. OK waits while `refused` says why a number is refused.
pub(crate) fn card(app: &mut SolveApp, ctx: &egui::Context, name: &str, typed: &mut Fields, refused: Option<&str>) -> Option<Action> {
    let card = Card { key: CARD, command: COMMAND, title: tr!("ui.drawing_panel.placed_symbol"), actions: ToolActions::confirm(refused.is_none()) };
    drawing_tool_panel::show(app, ctx, card, |_, body| {
        let Fields { scale, angle, answers } = typed;
        let handles: Vec<String> = answers.iter().map(|(key, _)| format!("drawing:placed_symbol:answer:{key}")).collect();
        let mut fields = vec![
            Field::value("drawing:placed_symbol:symbol", tr!("ui.drawing_panel.symbol"), name),
            Field::text("drawing:placed_symbol:scale", tr!("ui.drawing_panel.symbol_scale"), scale, "").target("drawing:placed_symbol:scale"),
            Field::text("drawing:placed_symbol:angle", tr!("ui.drawing_panel.angle"), angle, "").target("drawing:placed_symbol:angle"),
        ];
        // Each prompt by the key its symbol asks for it by.
        for ((key, answer), handle) in answers.iter_mut().zip(&handles) {
            fields.push(Field::text(handle, key.as_str(), answer, "").target(handle));
        }
        if let Some(why) = refused {
            fields.push(Field::error_status("refused", why));
        }
        body.fields(fields);
    })
}
