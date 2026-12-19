//! The Revision Tag tool's card and a placed tag's card (#19033), on the shared drawing tool card
//! ([`crate::drawing_tool_panel`]). The tool and the tag it edits live in
//! `drawing_workspace::revision_tag`; this builds only the cards' fields and actions.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::tool_form::Field;
use crate::tool_form::host::ToolActions;
use crate::ui_kit::Action;

const CARD: &str = "drawing:revision_tag";
const COMMAND: &str = "drawing.revision.tag.add.planned";

/// A tag's rows as the card edits them, borrowed from the tool's draft.
pub(crate) struct Rows<'a> {
    /// What the tag shows, or what a click places, or where to add a revision first.
    pub(crate) note: &'a str,
    /// The size and text typed; none while there is no revision to tag.
    pub(crate) typed: Option<(&'a mut String, &'a mut String)>,
    /// The tag shows a revision whose row is gone: its text can't be changed.
    pub(crate) lost: bool,
    /// Why the size typed is refused, if it is: OK waits, and the card says why.
    pub(crate) refused: Option<&'a str>,
}

/// The tool's card while placing (`placing`: Finish only, D08), else a placed tag's, with Cancel
/// and OK.
pub(crate) fn card(app: &mut SolveApp, ctx: &egui::Context, placing: bool, rows: Rows<'_>) -> Option<Action> {
    let title = tr!("ui.drawing_panel.revision_tag");
    let Rows { note, typed, lost, refused } = rows;
    let body = |_: &mut SolveApp, body: &mut crate::dialogs::tool_body::DesktopToolBody<'_>| {
        let mut fields = vec![Field::hint("drawing_revision_tag_note", note)];
        if let Some((size, text)) = typed {
            let default = tr!("ui.drawing_panel.default");
            fields.push(Field::text("drawing:revision_tag:size", tr!("ui.drawing_panel.size"), size, default).target("drawing:revision_tag:size"));
            // A lost tag shows its lost revision whatever its text says (`RevisionRecord::tag_text`).
            fields.push(
                Field::text("drawing:revision_tag:text", tr!("ui.drawing_panel.text"), text, "").target("drawing:revision_tag:text").enabled(!lost),
            );
            if !lost {
                fields.push(Field::hint("drawing_revision_tag_text_hint", tr!("ui.drawing_revision_tag.text_hint")));
            }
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
