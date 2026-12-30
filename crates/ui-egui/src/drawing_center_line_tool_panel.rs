//! The Center Line tool's card (#19942), on the shared drawing tool card ([`crate::drawing_tool_panel`]).
//! The tool, its picks and what Apply adds live in `drawing_workspace::centre_line`; this builds only the
//! card's fields and actions.
//!
//! It is a placing tool (D08): the picked holes are on the sheet as they are clicked. Apply keeps
//! them and starts the next line or circle; Finish does too, or with none started puts the tool
//! away. The Holes or edges selector is the shared `Control::Pick`: it shows how many holes or
//! edges are picked, waits for picks while the tool is in hand, and its × drops them.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::tool_form::host::{SecondaryAction, ToolActions};
use crate::tool_form::{Control, Field};
use crate::ui_kit::Action;

/// The card's key: its window, its remembered drag and its scenario handles.
const CARD: &str = "drawing:center_line";

/// What the card shows, borrowed from the tool's draft.
pub(crate) struct Rows<'a> {
    /// How many holes, or edges, are picked.
    pub(crate) holes: usize,
    /// The picks are straight edges, not holes.
    pub(crate) edges: bool,
    /// What they are on the sheet, or why the last hole was refused.
    pub(crate) result: &'a str,
    /// The last hole was refused: the result line says why.
    pub(crate) refused: bool,
    pub(crate) overshoot: &'a mut String,
    /// A pitch circle's radial lines start at its centre.
    pub(crate) from_centre: &'a mut bool,
    /// Set when the Holes or edges selector's × is pressed.
    pub(crate) clear: &'a mut bool,
}

/// The tool's card while it is in hand. Apply can be pressed with two or more holes picked. The
/// answer: Apply, Ok (Finish), Cancel (Escape or the close button), or none while the card stays
/// open.
pub(crate) fn placing(app: &mut SolveApp, ctx: &egui::Context, rows: Rows<'_>) -> Option<Action> {
    let Rows { holes, edges, result, refused, overshoot, from_centre, clear } = rows;
    // Labels are keys or English labels: the card's footer translates them, as a feature form's.
    let actions = ToolActions {
        accept: None,
        cancel: "ui.drawing_panel.finish",
        secondary: Some(SecondaryAction::ApplyAndContinue("Apply")),
        valid: holes >= 2,
        applying: false,
    };
    let card = Card { key: CARD, command: "drawing.center_line.add", title: tr!("ui.drawing_panel.center_line"), actions };
    let count_key = if edges { "ui.drawing_centre_line_tool.edges" } else { "ui.drawing_centre_line_tool.holes" };
    let count = solidcraft_ui_text::format(count_key, &[("count", &holes.to_string())]);
    let text = if holes == 0 { tr!("dialog.select") } else { count.as_str() };
    drawing_tool_panel::show(app, ctx, card, |_, body| {
        // The tool picks from the sheet while it is in hand, so the selector is always waiting.
        let mut pick = false;
        let holes_pick = Control::Pick {
            label: tr!("ui.drawing_centre_line_tool.holes_or_edges"),
            text,
            active: true,
            filled: holes > 0,
            tip: tr!("ui.drawing_centre_line_tool.pick_any"),
            clear_tip: "",
            handles: ["dialog:Holes", "dialog:Holes:clear"],
            pick: &mut pick,
            clear,
        };
        let line = if refused { "drawing:center_line:refused" } else { "drawing:center_line:result" };
        let mut fields = vec![
            Field::control("drawing:center_line:holes", holes_pick),
            Field::hint(line, result),
            Field::expr("drawing:center_line:overshoot", tr!("ui.drawing_centre_line_tool.overshoot"), overshoot, "2 mm"),
        ];
        // Straight edges never make a pitch circle.
        if !edges {
            fields.push(
                Field::toggle("drawing:center_line:from_centre", tr!("ui.drawing_centre_line_tool.from_centre"), from_centre)
                    .with_help(tr!("ui.drawing_centre_line_tool.from_centre_tip")),
            );
        }
        body.fields(fields);
    })
}
