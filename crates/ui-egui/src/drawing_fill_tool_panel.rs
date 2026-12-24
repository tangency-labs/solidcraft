//! The Hatch tool's card and a placed fill's card (#19046), on the shared drawing tool card
//! ([`crate::drawing_tool_panel`]). The tool and the fill it edits live in `drawing_workspace::fill`;
//! this builds only the cards' fields and actions.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::tool_form::Field;
use crate::tool_form::host::ToolActions;
use crate::ui_kit::Action;

const CARD: &str = "drawing:fill";
const COMMAND: &str = "drawing.hatch";

/// A fill's rows as the card edits them, borrowed from the tool's draft.
pub(crate) struct Rows<'a> {
    /// What the next click does, or what a placed fill has lost; none when there is nothing to say.
    pub(crate) note: Option<&'a str>,
    /// Which of `patterns` it is painted with.
    pub(crate) pattern: &'a mut usize,
    pub(crate) patterns: &'a [&'a str],
    /// The width of the pattern's lines as typed, with the width an empty field stands for; none for
    /// a solid fill.
    pub(crate) pen: Option<(&'a mut String, &'a str)>,
    /// Set when a placed fill's button is pressed, to pick another shape for it or to stop picking;
    /// none while filling.
    pub(crate) shape: Option<&'a mut bool>,
    /// Why the width typed is refused, if it is: OK waits, and the card says why.
    pub(crate) refused: Option<&'a str>,
}

/// The tool's card while filling (`placing`: Finish only, D08), else a placed fill's, with Cancel and
/// OK.
pub(crate) fn card(app: &mut SolveApp, ctx: &egui::Context, placing: bool, rows: Rows<'_>) -> Option<Action> {
    let title = tr!("cmd.drawing.hatch");
    let Rows { note, pattern, patterns, pen, shape, refused } = rows;
    let body = |_: &mut SolveApp, body: &mut crate::dialogs::tool_body::DesktopToolBody<'_>| {
        let mut fields = Vec::new();
        if let Some(note) = note {
            fields.push(Field::hint("drawing_fill_note", note));
        }
        fields.push(Field::choice("drawing:fill:pattern", tr!("ui.drawing_fill_tool.pattern"), pattern, patterns).target("drawing:fill:pattern"));
        if let Some((pen, width)) = pen {
            fields.push(Field::text("drawing:fill:pen", tr!("ui.drawing_fill_tool.pen"), pen, width).target("drawing:fill:pen"));
        }
        if let Some(shape) = shape {
            fields.push(Field::action("drawing:fill:shape", tr!("ui.drawing_fill_tool.change_shape"), true, shape).target("drawing:fill:shape"));
        }
        if let Some(why) = refused {
            fields.push(Field::error_status("refused", why));
        }
        body.fields(fields);
    };
    if placing {
        return drawing_tool_panel::placing(app, ctx, CARD, COMMAND, title, None, body);
    }
    drawing_tool_panel::show(app, ctx, Card { key: CARD, command: COMMAND, title, actions: ToolActions::confirm(refused.is_none()) }, body)
}
