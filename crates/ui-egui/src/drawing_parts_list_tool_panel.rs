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
    pub(crate) padding_horizontal: &'a mut String,
    pub(crate) padding_vertical: &'a mut String,
    pub(crate) columns: Vec<ColumnFields<'a>>,
    /// Whether the list has the columns that say where its parts came from.
    pub(crate) sources: &'a mut bool,
    pub(crate) hardware: &'a mut bool,
    /// Set when Renumber is pressed: the caller numbers the list again.
    pub(crate) renumber: &'a mut bool,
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
            fields.fields(vec![Field::hint("place", tr!("ui.drawing_parts_list.place"))]);
        }
    })
}

/// The card for a placed list: `list`'s fields, then Cancel, Apply and OK (D08). The answer: the
/// button pressed, if any.
pub(crate) fn editing(app: &mut SolveApp, ctx: &egui::Context, title: &str, list: ListFields<'_>) -> Option<ui_kit::Action> {
    let ListFields { model, heading, row_height, padding_horizontal, padding_vertical, columns, sources, hardware, renumber, refused } = list;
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
        if let Some(why) = refused {
            list.push(Field::error_status("refused", why));
        }
        let renumber_row = Field::action("renumber", tr!("ui.drawing_panel.renumber"), true, renumber)
            .with_help(tr!("ui.drawing_parts_list.renumber"))
            .target("drawing:parts_list:renumber");
        let sources = Field::toggle("sources", tr!("bom.sources"), sources).target("drawing:parts_list:sources");
        list.push(Field::section("items", tr!("ui.drawing_panel.items"), true, vec![renumber_row, sources]));
        let padding = vec![
            Field::expr("padding_horizontal", tr!("ui.drawing_panel.padding_horizontal"), padding_horizontal, "")
                .with_help(tr!("ui.drawing_panel.padding_horizontal_help"))
                .with_quantity(Quantity::Length)
                .target("drawing:parts_list:padding_horizontal"),
            Field::expr("padding_vertical", tr!("ui.drawing_panel.padding_vertical"), padding_vertical, "")
                .with_help(tr!("ui.drawing_panel.padding_vertical_help"))
                .with_quantity(Quantity::Length)
                .target("drawing:parts_list:padding_vertical"),
        ];
        list.push(Field::section("padding", tr!("ui.drawing_panel.padding"), true, padding));
        fields.fields(list);
    })
}
