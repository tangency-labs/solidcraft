//! Keyboard focus across the app. Not a drawn element, so it lives outside the element files the
//! gallery guard checks.
//!
//! - Tab or Shift+Tab into a text or number box selects its text, so typing replaces the value. A
//!   click still puts the caret where it lands. One egui plugin does this for every kit text box
//!   ([`install_keyboard_focus`]); egui's own `DragValue` already selects on focus.
//! - Tables move the keyboard between cells: Enter commits a cell and goes to the one below in the
//!   same column, Shift+Enter to the one above ([`cell_key`], [`land_in_cell`], [`landing`]).
//! - A word being composed with an input method stays through the app's logic-only updates, which
//!   paint no text box ([`install_keyboard_focus`], #24656).
use egui::text::{CCursor, CCursorRange};
use std::collections::HashMap;

/// Select every character of the box `id` shows `text` in, with the caret at the end.
pub fn select_all_text(ctx: &egui::Context, id: egui::Id, text: &str) {
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))));
    state.store(ctx, id);
}

/// Give a box the keyboard unless it has it. For a box asked for at every frame: each request for
/// the keyboard makes the window restart the input method, which drops a word being composed and,
/// with an Asian input method on Windows, can hold the window (#25765).
pub fn hold_focus(response: &egui::Response) {
    if !response.has_focus() {
        response.request_focus();
    }
}

/// Make Tab and Shift+Tab select the text of the box they land in, in every viewport of `ctx`.
/// Cheap to call every frame: the plugin is added once.
pub fn install_keyboard_focus(ctx: &egui::Context) {
    let installed = egui::Id::unique("sc_keyboard_focus_installed");
    if !ctx.data(|d| d.get_temp::<bool>(installed).unwrap_or(false)) {
        ctx.add_plugin(TabSelects::default());
        ctx.data_mut(|d| d.insert_temp(installed, true));
    }
    keep_input_method(ctx);
}

/// What the main window's last pass asked of the input method, and whether a pass is running.
#[derive(Default)]
struct KeptInputMethod {
    in_pass: bool,
    painted: Option<egui::output::IMEOutput>,
}

impl egui::Plugin for KeptInputMethod {
    fn debug_name(&self) -> &'static str {
        "solidcraft_kept_input_method"
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
            self.in_pass = true;
        }
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        if ctx.viewport_id() == egui::ViewportId::ROOT {
            self.in_pass = false;
            self.painted = ctx.output(|o| o.ime);
        }
    }
}

/// In logic run without a pass (a control request wakes one, on either window runner), ask the
/// input method for what the last pass asked. That logic paints no text box, so its output asks
/// for none, and the window runner would turn the input method off, dropping a word being
/// composed every few seconds while the assistant or a tool is connected (#24656).
fn keep_input_method(ctx: &egui::Context) {
    let plugin = ctx.plugin_or_default::<KeptInputMethod>();
    let (in_pass, painted) = {
        let kept = plugin.lock();
        (kept.in_pass, kept.painted)
    };
    if in_pass || ctx.viewport_id() != egui::ViewportId::ROOT {
        return;
    }
    if let Some(ime) = painted {
        // A composition the pass interrupted is not interrupted again.
        ctx.output_mut(|o| o.ime = o.ime.or(Some(egui::output::IMEOutput { should_interrupt_composition: false, ..ime })));
    }
}

fn text_escape_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique("sc_text_edit_owned_escape").with(viewport)
}

/// Escape belonged to a text editor before egui cleared its focus. Keep the
/// ownership for every layout pass of the same frame, but not the next press.
pub fn text_edit_owned_escape(ctx: &egui::Context) -> bool {
    text_edit_escape_owner(ctx).is_some()
}

/// The particular editor that owned Escape before egui removed its focus.
pub fn text_edit_escape_owner(ctx: &egui::Context) -> Option<egui::Id> {
    let frame = ctx.cumulative_frame_nr();
    let id = text_escape_id(ctx.viewport_id());
    ctx.data(|d| d.get_temp::<(u64, egui::Id)>(id)).filter(|(f, _)| *f == frame).map(|(_, owner)| owner)
}

fn focused_text_id() -> egui::Id {
    egui::Id::unique("sc_keyboard_focus_text")
}

/// A kit text box with the keyboard notes its length each pass, so the plugin selects exactly its
/// characters when the keyboard arrived by Tab. Called by `text_menu::menu`, which every kit text
/// box draws through.
pub(crate) fn note_focused_text(ctx: &egui::Context, id: egui::Id, chars: usize) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(focused_text_id(), (pass, id, chars)));
}

/// Per viewport: the box that had the keyboard at the end of the last pass, and the frame Tab was
/// last pressed in.
#[derive(Default)]
struct TabSelects {
    tab_pressed: bool,
    tab_frame: HashMap<egui::ViewportId, u64>,
    last: HashMap<egui::ViewportId, Option<egui::Id>>,
}

impl egui::Plugin for TabSelects {
    fn debug_name(&self) -> &'static str {
        "solidcraft_tab_selects"
    }

    // Raw input, before any widget consumes the key.
    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        // The preceding pass still knows which editor had focus. Focus::begin_pass
        // will clear it before the app can ask egui_wants_keyboard_input().
        let escape = input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. } if !modifiers.any()));
        if escape
            && let Some(id) = self.last.get(&input.viewport_id).copied().flatten()
            && egui::text_edit::TextEditState::load(ctx, id).is_some()
        {
            let frame = ctx.cumulative_frame_nr_for(input.viewport_id);
            ctx.data_mut(|d| d.insert_temp(text_escape_id(input.viewport_id), (frame, id)));
        }
        self.tab_pressed |= input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. }
                if !modifiers.any() || modifiers.shift_only())
        });
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let viewport = ctx.viewport_id();
        let frame = ctx.cumulative_frame_nr();
        if std::mem::take(&mut self.tab_pressed) {
            self.tab_frame.insert(viewport, frame);
        }
        let focused = ctx.memory(|m| m.focused());
        let before = self.last.insert(viewport, focused).flatten();
        let Some(id) = focused.filter(|id| Some(*id) != before) else { return };
        // Shift+Tab hands the focus over a frame later than Tab does.
        let by_tab = self.tab_frame.get(&viewport).is_some_and(|tab| frame <= tab + 1);
        let by_pointer = ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_down() || i.pointer.any_released());
        if !by_tab || by_pointer {
            return;
        }
        let pass = ctx.cumulative_pass_nr();
        let noted = ctx.data(|d| d.get_temp::<(u64, egui::Id, usize)>(focused_text_id()));
        if let Some((_, _, chars)) = noted.filter(|(drawn, noted, _)| *drawn == pass && *noted == id) {
            let mut state = egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(chars))));
            state.store(&ctx, id);
        }
    }
}

/// A keyboard move out of a table cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKey {
    /// Enter: commit, then the cell below in the same column.
    Down,
    /// Shift+Enter: commit, then the cell above.
    Up,
    /// Tab: the next cell of the row, then the first of the next row.
    Next,
    /// Shift+Tab: the previous cell, then the last of the row above.
    Previous,
}

/// The fresh Enter, Shift+Enter, Tab or Shift+Tab pressed this pass, read from the raw events as
/// the cells' own commits read them (an accepted completion has already taken its Enter). Only
/// `focused` cells ask: the one that has the keyboard or had it last pass.
pub fn cell_key(ui: &egui::Ui, focused: bool) -> Option<CellKey> {
    if !focused {
        return None;
    }
    ui.input(|i| {
        i.raw.events.iter().find_map(|event| match event {
            egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => {
                let shift = modifiers.shift_only();
                if !shift && modifiers.any() {
                    return None;
                }
                match key {
                    egui::Key::Enter => Some(if shift { CellKey::Up } else { CellKey::Down }),
                    egui::Key::Tab => Some(if shift { CellKey::Previous } else { CellKey::Next }),
                    _ => None,
                }
            }
            _ => None,
        })
    })
}

/// Where a keyboard move in a table lands: its row and column keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Landing {
    row: String,
    column: String,
}

fn landing_id(table: egui::Id) -> egui::Id {
    table.with("sc_cell_landing")
}

/// Send the keyboard of `table` to the cell at `row`, `column`. It takes the focus, with its text
/// selected, when it draws next ([`landing`]).
pub fn land_in_cell(ctx: &egui::Context, table: egui::Id, row: &str, column: &str) {
    ctx.data_mut(|d| d.insert_temp(landing_id(table), Landing { row: row.to_owned(), column: column.to_owned() }));
}

/// Whether a keyboard move of `table` is about to land in `row`. A table builds that row even off
/// screen, so the cell can take the focus and scroll into view.
pub fn landing_in_row(ctx: &egui::Context, table: egui::Id, row: &str) -> bool {
    ctx.data(|d| d.get_temp::<Landing>(landing_id(table))).is_some_and(|l| l.row == row)
}

/// Called by each cell after drawing its box: when this cell is where a keyboard move lands, it
/// takes the focus with `text` selected and scrolls into view. Returns whether it landed.
pub fn landing(ui: &egui::Ui, table: egui::Id, row: &str, column: &str, response: &egui::Response, text: &str) -> bool {
    let id = landing_id(table);
    let here = ui.ctx().data(|d| d.get_temp::<Landing>(id)).is_some_and(|l| l.row == row && l.column == column);
    if here {
        ui.ctx().data_mut(|d| d.remove_temp::<Landing>(id));
        response.request_focus();
        select_all_text(ui.ctx(), response.id, text);
        response.scroll_to_me(None);
    }
    here
}

/// Keep Tab and Shift+Tab with the focused cell `response` for the next pass, so the table moves
/// between its cells instead of egui's focus order stepping onto the row's buttons. Arrows stay
/// with the caret.
pub fn keep_tab_in_cell(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() {
        let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
    }
}

#[cfg(test)]
#[path = "keyboard_focus_tests.rs"]
mod tests;
