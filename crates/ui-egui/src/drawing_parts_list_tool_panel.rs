//! The Parts List tool's card ([`drawing_tool_panel`]): the fields of a list through the shared form
//! renderer. The drawing workspace's Parts List (`drawing_workspace::parts_list`) owns what is typed
//! and what the buttons do; this module only presents it, as a tool source the UI guard checks.
use solidcraft_ui_intent::form::Quantity;

use crate::{
    SolveApp,
    dialogs::tool_body::ToolBody,
    drawing_tool_panel::{self, Card},
    tool_form::{
        Field,
        host::{SecondaryAction, ToolActions},
    },
    ui_kit,
};

/// The card's id: its window, its remembered drag and its handles.
const CARD: &str = "sc_drawing_parts_list";
/// The command whose icon heads the card.
const COMMAND: &str = "drawing.parts_list";
/// The heading's segments, as tests and agents click them.
const HEADING_TARGETS: [&str; 2] = ["drawing:parts_list:heading:top", "drawing:parts_list:heading:bottom"];
/// The anchor corner's list, as tests and agents open it.
const CORNER_TARGET: &str = "drawing:parts_list:corner";

/// One column of a list, as typed: whether it prints, and its width.
pub(crate) struct ColumnFields<'a> {
    /// The column's own name, which its field ids and test handles carry.
    pub(crate) name: &'a str,
    pub(crate) heading: &'a str,
    pub(crate) shown: &'a mut bool,
    pub(crate) width: &'a mut String,
}

/// A placed list's fields, as typed.
pub(crate) struct ListFields<'a> {
    pub(crate) model: &'a str,
    /// 0: the heading at the top; 1: at the bottom.
    pub(crate) heading: &'a mut usize,
    pub(crate) row_height: &'a mut String,
    /// What the list is anchored to, when it is a point of its sheet: the card names it.
    pub(crate) anchor: Option<&'a str>,
    /// The corner of the list on its anchor, 0 to 3: top left, top right, bottom left, bottom right;
    /// none for a list placed free.
    pub(crate) corner: Option<&'a mut usize>,
    pub(crate) columns: Vec<ColumnFields<'a>>,
    pub(crate) hardware: &'a mut bool,
    /// Set when Renumber is pressed: the caller numbers the list again.
    pub(crate) renumber: &'a mut bool,
    /// Set when Pick anchor is pressed: the caller starts or stops picking a new anchor on the sheet.
    pub(crate) pick_anchor: &'a mut bool,
    /// Whether the next click on the sheet picks the list's anchor: the card says so.
    pub(crate) picking: bool,
    /// What the chosen corner puts the list in the way of, if anything: the card warns of it.
    pub(crate) clash: Option<&'a str>,
    /// Why the fields make no list, if they don't: OK and Apply wait, and the card says why.
    pub(crate) refused: Option<&'a str>,
}

/// The card while placing: how to place a list when `hint`, and Finish, which puts the tool down
/// (D08). The answer: the button pressed, if any.
pub(crate) fn placing(app: &mut SolveApp, ctx: &egui::Context, title: &str, hint: bool) -> Option<ui_kit::Action> {
    // The footer translates the key.
    let actions = ToolActions { accept: None, cancel: "ui.drawing_panel.finish", secondary: None, valid: true, applying: false };
    drawing_tool_panel::show(app, ctx, Card { key: CARD, command: COMMAND, title, actions }, |_, fields| {
        if hint {
            fields.fields(vec![
                Field::hint("place", tr!("ui.drawing_parts_list.place")),
                Field::hint("place_on_points", tr!("ui.drawing_parts_list.place_on_points")),
            ]);
        }
    })
}

/// The card for a placed list: `list`'s fields, then Cancel, Apply and OK (D08). The answer: the
/// button pressed, if any.
pub(crate) fn editing(app: &mut SolveApp, ctx: &egui::Context, title: &str, list: ListFields<'_>) -> Option<ui_kit::Action> {
    let ListFields { model, heading, row_height, anchor, corner, columns, hardware, renumber, pick_anchor, picking, clash, refused } = list;
    let actions = ToolActions { secondary: Some(SecondaryAction::ApplyAndContinue("Apply")), ..ToolActions::confirm(refused.is_none()) };
    // Each column's field ids and test handles, by the column's own name.
    let names: Vec<[String; 4]> = columns
        .iter()
        .map(|c| {
            let n = c.name;
            [
                format!("shown_{n}"),
                format!("width_{n}"),
                format!("drawing:parts_list:column:{n}:shown"),
                format!("drawing:parts_list:column:{n}:width"),
            ]
        })
        .collect();
    let sides = [tr!("ui.top"), tr!("ui.bottom")];
    let corners = [tr!("ui.top_left"), tr!("ui.top_right"), tr!("ui.bottom_left"), tr!("ui.bottom_right")];
    drawing_tool_panel::show(app, ctx, Card { key: CARD, command: COMMAND, title, actions }, |_, fields| {
        let mut rows = Vec::new();
        for (column, [shown, width, shown_at, width_at]) in columns.into_iter().zip(&names) {
            rows.push(Field::toggle(shown, column.heading, column.shown).target(shown_at));
            rows.push(
                Field::expr(width, tr!("ui.width"), column.width, tr!("ui.drawing_panel.auto")).with_quantity(Quantity::Length).target(width_at),
            );
        }
        let mut list = vec![
            Field::value("model", tr!("ui.drawing_panel.model"), model),
            Field::segments("heading", tr!("ui.drawing_panel.heading"), heading, &sides, &HEADING_TARGETS),
            Field::expr("row_height", tr!("ui.drawing_panel.row_height"), row_height, "")
                .with_quantity(Quantity::Length)
                .target("drawing:parts_list:row_height"),
            Field::section("columns", tr!("ui.drawing_panel.columns"), true, rows),
            Field::toggle("press_in_hardware", tr!("ui.drawing_panel.press_in_hardware"), hardware).target("drawing:parts_list:press_in_hardware"),
        ];
        // After the row height, where the list's place is read.
        let mut at = 3;
        if let Some(anchor) = anchor {
            list.insert(at, Field::value("anchored_to", tr!("ui.drawing_parts_list.anchored_to"), anchor));
            at += 1;
        }
        if let Some(corner) = corner {
            list.insert(at, Field::choice("corner", tr!("ui.drawing_panel.anchor_corner"), corner, &corners).target(CORNER_TARGET));
            at += 1;
            if let Some(why) = clash {
                list.insert(at, Field::warning("corner_clash", why));
                at += 1;
            }
        }
        // Any list can be put on a new anchor, a free one too.
        let pick = Field::action("pick_anchor", tr!("ui.drawing_parts_list.pick_anchor"), true, pick_anchor)
            .with_help(tr!("ui.drawing_parts_list.pick_anchor_hint"))
            .target("drawing:parts_list:pick_anchor");
        list.insert(at, pick);
        if picking {
            list.insert(at + 1, Field::hint("picking", tr!("ui.drawing_parts_list.pick_anchor_hint")));
        }
        if let Some(why) = refused {
            list.push(Field::error_status("refused", why));
        }
        let renumber_row = Field::action("renumber", tr!("ui.drawing_panel.renumber"), true, renumber)
            .with_help(tr!("ui.drawing_parts_list.renumber"))
            .target("drawing:parts_list:renumber");
        list.push(Field::section("items", tr!("ui.drawing_panel.items"), true, vec![renumber_row]));
        fields.fields(list);
    })
}
