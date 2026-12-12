//! A revision table's editor in its own window in the middle of the app (#18983), not the right
//! panel. The window is the kit's centred card; each frame it takes the width its table asked for,
//! and the card itself stays inside the app window. Its body is the table's rows
//! ([`super::revision_table::editor`]). A parts list is edited in the right panel, as before.
use solidcraft_engine::doc::drawing::table::Kind;
use solidcraft_theme::Tokens;

use crate::{SolveApp, ui_kit};

/// The open table window: its table, the width it shows at, and the window it opened in. Every app
/// window draws the drawing's cards, so like the Add Sheet card it paints only there (#20937).
#[derive(Clone, Copy, Debug)]
pub(super) struct TableWindow {
    table: u64,
    width: f32,
    window: solidcraft_views::WindowId,
}

/// Whether `table` is a revision table of the open drawing.
fn is_revision_table(app: &SolveApp, table: u64) -> bool {
    app.session
        .drawing("drawing.inspect")
        .is_ok_and(|drawing| drawing.tables.by_id(table).is_some_and(|placed| matches!(placed.kind, Kind::Revision)))
}

/// Open revision table `table`'s window, at the width an Add Sheet card does; it grows to fit the
/// table's columns.
pub(super) fn open(app: &mut SolveApp, table: u64) {
    if !is_revision_table(app, table) {
        return;
    }
    let window = app.view_windows.current_window();
    app.drawing_workspace.table_window = Some(TableWindow { table, width: Tokens::get().form_card_width * 2.5, window });
}

/// Whether the open window's grid has a cell edit open. Esc's routing asks before the window is
/// drawn: egui has already taken the focus from the cell's editor by then, so without this the
/// edit's Esc would reach the drawing's own Esc and close the window ([`super::escape_panel`]).
/// (The grid itself keeps the keyboard through Esc, so a range needs nothing here.)
pub(crate) fn editing(app: &SolveApp, ctx: &egui::Context) -> bool {
    super::active(app)
        && app.drawing_workspace.table_window.is_some_and(|open| open.window == app.view_windows.current_window())
        && super::revision_table::editing(ctx)
}

/// The open table window, if any: the revision table's rows inside the kit's centred card.
pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut open) = app.drawing_workspace.table_window.take() else { return };
    // Another window's frame leaves it as it is; leaving the Drawing workspace closes it.
    if open.window != app.view_windows.current_window() {
        app.drawing_workspace.table_window = Some(open);
        return;
    }
    if !super::active(app) {
        return;
    }
    let title = solidcraft_ui_text::tr("ui.drawing_panel.revision_table");
    let icon = solidcraft_engine::find_command("drawing.revision_table").map_or("", |c| c.icon);
    // A table an undo took away keeps the window, which says so; its close button closes it.
    let here = is_revision_table(app, open.table);
    let mut overflow = 0.0;
    let closed = ui_kit::Window::new(egui::Id::unique(("sc_drawing_table_window", open.table)), icon, title)
        .cards(open.width / Tokens::get().form_card_width)
        .show_body(ctx, |ui| {
            if here {
                overflow = super::revision_table::editor(app, ui, open.table);
            } else {
                ui_kit::text(ui, solidcraft_ui_text::tr("ui.drawing_table_window.gone"), ui_kit::Text::Note("drawing_table_window_gone"));
            }
        });
    // Esc the grid left (no cell edit or range to cancel) closes the window, as a footer's Cancel
    // would. With nothing focused the drawing's own Esc closes it first ([`super::close_panel`]).
    let closed = closed || (!app.esc_handled && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)));
    if !closed {
        // Columns wider than the card: the card takes that much more next frame (the kit keeps it
        // inside the app window, and the grid scrolls sideways past that).
        if overflow.is_finite() && overflow > 0.5 {
            open.width = (open.width + overflow).min(Tokens::get().form_card_width * 16.0);
        }
        app.drawing_workspace.table_window = Some(open);
    }
}
