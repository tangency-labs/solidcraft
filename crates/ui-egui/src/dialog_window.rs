//! A command dialog in a native window of its own (#12266), so it can sit on another screen while
//! the model takes the whole view. The dialog stays the app's one open dialog (`app.dialog`): only
//! where its card is drawn changes, so picking in the view, its fields, the preview, OK, Apply, Esc
//! and Undo work as they do docked. The window wraps the card, as the docked card's place does;
//! the system's close button docks it back and never cancels the command. Where the window stood
//! is kept for the session, so the next dialog moved out opens there.
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// The native window's viewport.
pub(crate) fn viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("sc_dialog_window")
}

/// The card's size the window opens at when none was measured yet.
const FIRST_SIZE: egui::Vec2 = egui::vec2(360.0, 480.0);

/// The pop-out state, kept for the session only.
#[derive(Debug, Default)]
pub(crate) struct DialogWindow {
    /// The dialog drawn in its own window, by its `opened` stamp: a dialog opened after it, or the
    /// same command opened again, starts docked.
    popped: Option<u64>,
    /// Where the window last stood (outer top-left, in logical points).
    place: Option<egui::Pos2>,
    /// The window exists for this showing: its place is given only when it opens, as the
    /// Assistant's is (giving it every frame made the system chase its own rounding).
    placed: bool,
    /// When the system was first asked for the window (egui's clock, in seconds): the card stays
    /// docked until the window exists, and goes back with a reason if it never does.
    opening: Option<f64>,
    /// The main window's pass ([`egui::Context::cumulative_pass_nr`]) that last asked for the
    /// window or found it open: a pass that skipped it means its design was behind another tab,
    /// whose passes do not keep the window, so its opening starts again (#34244 review). Counted
    /// in passes, not seconds, so a slow frame does not restart the timeout.
    asked: Option<u64>,
    /// A form field to give the keyboard in the window's next frame: the docked card gives it in
    /// the main window, which does not hold the window's fields.
    focus_next: Option<(egui::Id, usize)>,
    /// The size of the monitor the window was last drawn on, as the system gives it: the card's
    /// room is held to the height the window may take there ([`room_height`]).
    monitor: Option<egui::Vec2>,
    /// Keys pressed in the window with no field holding the keyboard, by their key names: the app
    /// runs the dialog commands bound to them in its next frame ([`run_keys`]), as the main
    /// window's shortcuts run them for a docked card.
    pub(crate) keys_out: Vec<String>,
    /// The keys above were met in this pass and wait for a change that is still worked out
    /// ([`run_keys`]): [`drop_keys`], at the end of the same pass, leaves them for the next (#34244
    /// review).
    keys_held: bool,
    /// How many of the keys above, from the first on, are an Undo or a Redo of the design for good: met with
    /// nothing of the dialog's to step, they wait for a change still worked out, and a pick made in the
    /// dialog meanwhile is not what they take back (#34244 review).
    keys_of_design: usize,
    /// A bare Enter pressed while a key above still waits (an Undo of the design), with its Shift:
    /// the main window runs its shortcuts before the docked card reads Enter, so it is given to
    /// the dialog once those keys have run (#34244 review).
    pub(crate) enter_later: Option<bool>,
    /// An Escape pressed while a key above still waits, which it must not take back: a Save or an
    /// Undo of the design is not the draft's to cancel. The dialog gets it once those keys have run,
    /// as the docked card reads Escape after the main window's shortcuts (#34244 review).
    pub(crate) escape_later: bool,
    /// OK, Apply or Cancel clicked in the window while a key above still waits: it goes to the
    /// dialog once that key has run ([`answer`]).
    answer_later: Option<crate::ui_kit::Action>,
    /// A click, an Enter or an Escape the window's runner has and the window has not read yet
    /// ([`unread_answer`]): docking waits for it, as it may be the dialog's OK, Apply or Cancel
    /// (#34244 review).
    click_held: bool,
    /// The system's close button or Dock Dialog was pressed while a key or a click above still
    /// waits: the dialog docks once it has been answered, so an OK given just before is not lost
    /// (#34244 review).
    dock_later: bool,
    /// A save still takes the value of a field of the window ([`Chords::value_out`]): docking waits for it,
    /// as the docked card has other fields (#34244 review).
    value_out: bool,
    /// The dialog in its window, by its `opened` stamp, and which of its prompts (Save Preset, Define
    /// weld) are open and were given the system's keyboard in the window they are drawn in: one opened
    /// while another still is gets it too. The dialogs of the other designs share this state, so only
    /// that one takes it back.
    pub(crate) prompt_focused: Option<(u64, [bool; 7])>,
    /// What the Edit menu's items would do in the window while it has the system's keyboard focus
    /// ([`edit_menu`]): its fields are its own, and the main window's pass does not see them.
    edit: Option<crate::edit_clipboard::EditMenu>,
    /// The keys of an Edit menu item meant for a field of the window ([`press_there`]): the window's next
    /// pass reads them as pressed in it.
    menu_keys: Vec<egui::Event>,
    /// The Undo or Redo of an Edit menu item meant for the design of the window's dialog
    /// ([`choose_there`]): the window's next pass queues it with its keys.
    menu_commands: Vec<&'static str>,
}

/// How long the system may take to open the window before the dialog docks back.
const OPEN_SECONDS: f64 = 2.0;

/// Passes the main window may run without asking for the window before its showing counts as
/// suspended (a pass discarded and run again by egui asks once more, so one spare pass).
const ASK_GAP_PASSES: u64 = 2;

/// What was pressed in the native window this frame. That window has its own keyboard, so the
/// dialog's Enter and Esc handling, which reads the main window's, also takes these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Keys {
    pub enter: bool,
    /// Shift held on that Enter (#18455: Shift+Enter makes an Extrude a new body).
    pub enter_shift: bool,
    /// An Enter pressed in the window, also one a field of the window took: its Shift is
    /// `enter_shift`, never the main window's (#34244 review).
    pub enter_pressed: bool,
    pub escape: bool,
    /// Undo (`true`) or Redo pressed for the dialog's last handle drag or pick.
    pub step: Option<bool>,
    /// The window's field holding the keyboard after the card was drawn.
    pub focused: Option<egui::Id>,
    /// Text typed, pasted or deleted in the window: the dialog's handle drags are forgotten, as the
    /// main window forgets them for the docked card. A click is not counted here: whether it
    /// picked is known only once it ends, so the dialog decides that on the release.
    pub typed: bool,
    /// Whether the window has the system's keyboard focus: its field focus is the one that counts.
    pub active: bool,
    /// A pointer press in the window: it is outside the Assistant's transcript, so the chat no
    /// longer holds the keyboard ([`crate::agent_chat`]), as after a press elsewhere in the app.
    pub clicked: bool,
    /// The first key of a two-key shortcut waited for its second ([`Chords::first`]), and something
    /// else was done in the window: the wait ends, as it does in the main window.
    pub ends_wait: bool,
}

/// The keys that step the open dialog back or forward, worked out before the card is drawn (the
/// window reads its own keyboard, without the app): none for a direction with nothing to step.
#[derive(Debug, Default)]
pub(crate) struct Chords {
    pub undo: Vec<String>,
    pub redo: Vec<String>,
    /// Undo's keys in a frame whose primary release may pick: that pick is recorded before the
    /// step, so Undo takes it back even when no step existed before the click.
    pub undo_after_click: Vec<String>,
    /// The dialog's value field: Undo and Redo also work while it has the keyboard.
    pub value_focus: Option<egui::Id>,
    /// The keys bound to Dialog OK and Pop Out Dialog: a modified Enter among them (Ctrl+Enter) is
    /// that command's, not the dialog's Enter.
    pub commands: Vec<String>,
    /// Those of Dialog OK and Dialog Apply, which also run from the value field
    /// ([`crate::dialogs::confirms_from_value`]).
    pub confirm: Vec<String>,
    /// Something else holds the app's input (an issue report being reviewed, a modal card of the
    /// main window): the window's keys step nothing and run no command, as the main window's
    /// shortcuts don't, and a field focus asked for waits.
    pub blocked: bool,
    /// A held key runs its command once (Preferences: a shortcut pressed again ends its tool), as
    /// the main window's keymap skips the repeats then.
    pub once: bool,
    /// The first key of a two-key shortcut (#12190) that waits for its second now.
    pub first: Option<String>,
    /// The two-key shortcuts that key can complete, and those that one of the window's own commands
    /// ([`COMMANDS`]) has: a key that begins or completes one is the app's.
    pub pairs: Vec<String>,
    /// The field that gave its value to a save in the frame before ([`crate::save_typed::box_left`]).
    pub box_left: Option<egui::Id>,
    /// Said by the card as it is drawn: a save asked for in a field of the window has not taken its value
    /// yet ([`crate::save_typed::takes_value`]).
    pub value_out: std::cell::Cell<bool>,
}

/// The commands a key pressed in the window runs, besides Save and Save As, whose keys are fixed
/// ([`run_keys`]).
pub(crate) const COMMANDS: [&str; 6] = ["ui.dialog_ok", "ui.dialog_apply", "ui.dialog_pop_out", "edit.undo", "edit.redo", "file.save_all"];

/// Whether this build can open native windows: the web build, and a host that draws every
/// viewport inside the main one, cannot (there the docked card is already a floating window).
pub(crate) fn available(ctx: &egui::Context) -> bool {
    cfg!(not(target_arch = "wasm32")) && !ctx.embed_viewports()
}

/// Dialogs that can move out: a delete confirmation stays over the window it asks about, a
/// plugin's picker belongs to the plugin's own form, and the T-spline editor has no card to move,
/// only its cage in the view.
pub(crate) fn movable(kind: &Kind) -> bool {
    !matches!(kind, Kind::ConfirmDelete { .. } | Kind::PluginPick { .. } | Kind::TsplineEdit(_))
}

/// Whether `d` is drawn in its own window.
pub(crate) fn shows(window: &DialogWindow, d: &Dialog) -> bool {
    window.popped == Some(d.opened)
}

/// Moves the dialog opened as `opened` into its own window, or docks it back.
pub(crate) fn flip(window: &mut DialogWindow, opened: u64) {
    window.popped = if window.popped == Some(opened) { None } else { Some(opened) };
    end_showing(window);
}

/// The header's button: the dialog opened as `opened` moves out, or docks. Docking drops what waits
/// in the window, so it comes after the keys pressed before it, as the system's close button does
/// (#34244 review).
pub(crate) fn press_button(window: &mut DialogWindow, opened: u64) {
    if window.popped == Some(opened) && docking_waits(window) {
        window.dock_later = true;
    } else {
        flip(window, opened);
    }
}

/// Forgets what belonged to the window's showing that ends: its place given, its opening time (a
/// later attempt gets the whole timeout), a field it was to focus, and keys not run yet.
pub(crate) fn end_showing(window: &mut DialogWindow) {
    window.placed = false;
    window.opening = None;
    window.focus_next = None;
    window.dock_later = false;
    window.click_held = false;
    window.value_out = false;
    window.edit = None;
    window.menu_keys.clear();
    window.menu_commands.clear();
    clear_keys(window);
}

/// What the Edit menu's items would do in the dialog's own window, while that has the keyboard: they go
/// to it then ([`crate::edit_clipboard::menu_edit`]). `ctx`'s pass says which window has it now: the
/// menu bar is brought up to date before the dialog is drawn, so what the window last said may be
/// older than a click back into the main window (#34244 review).
pub(crate) fn edit_menu(app: &SolveApp, ctx: &egui::Context) -> Option<crate::edit_clipboard::EditMenu> {
    let menu = app.dialog_window.edit.filter(|_| owner(app).is_some())?;
    let left = ctx.input(|i| i.raw.viewports.get(&viewport()).is_some_and(|window| window.focused == Some(false)));
    (!left).then_some(menu)
}

/// Whose dialog the window draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// The design the app holds now.
    Held,
    /// A design shown in a window of its own: its dialog waits with it between its own passes.
    Beside,
}

/// The design whose dialog is in the window; `None` once that dialog has closed or docked.
fn owner(app: &SolveApp) -> Option<Owner> {
    let held = app.dialog.as_ref().is_some_and(|d| shows(&app.dialog_window, d));
    let beside = || app.docs.beside_dialogs().any(|d| shows(&app.dialog_window, d));
    if held { Some(Owner::Held) } else { beside().then_some(Owner::Beside) }
}

/// Whether the window's dialog is of another design than the app holds now (#34244 review): the menu
/// bar's Undo and Redo are that design's while the window has the keyboard.
pub(crate) fn of_design_beside(app: &SolveApp) -> bool {
    owner(app) == Some(Owner::Beside)
}

/// Whether a text field or a table of the dialog's own window had the keyboard when the window was last drawn.
pub(crate) fn field_has_keyboard(app: &SolveApp) -> bool {
    owner(app).is_some() && app.dialog_window.edit.is_some_and(|menu| menu.paste_text)
}

/// Presses `keys` in the dialog's own window: the menu bar's Undo and Redo while a field there has the keyboard
/// ([`crate::edit_clipboard::menu_edit`]). The main window's input does not reach that field (#34244 review).
pub(crate) fn press_there(app: &mut SolveApp, keys: impl IntoIterator<Item = egui::Event>) {
    app.dialog_window.menu_keys.extend(keys);
}

/// Runs the menu bar's Undo or Redo (`command`) as the window's own key does: on its dialog's drags and
/// picks first, then on that dialog's design, once the app holds it ([`run_keys`]).
pub(crate) fn choose_there(app: &mut SolveApp, command: &'static str) {
    app.dialog_window.menu_commands.push(command);
}

/// Whether a key pressed in the window still waits for the app.
fn keys_wait(window: &DialogWindow) -> bool {
    !window.keys_out.is_empty() || window.enter_later.is_some() || window.escape_later
}

/// Whether a key pressed in the window, or a click that may be on its OK, Apply or Cancel, still waits.
fn answers_wait(window: &DialogWindow) -> bool {
    keys_wait(window) || window.answer_later.is_some() || window.click_held
}

/// Whether the dialog has to stay in its window a little longer: for what was pressed there, or for a save
/// that takes the value of one of its fields.
fn docking_waits(window: &DialogWindow) -> bool {
    answers_wait(window) || window.value_out
}

/// Whether the window's runner has a click, an Enter, an Escape or typing for its next pass: typing
/// still has to reach its field before the window goes
/// ([`solidcraft_window_gpu::waiting`]). The web build has no such window.
fn unread_answer(ctx: &egui::Context) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let waiting = solidcraft_window_gpu::waiting::waiting(ctx, viewport());
        waiting.click || waiting.answer || waiting.typing || waiting.key
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        false
    }
}

fn clear_keys(window: &mut DialogWindow) {
    window.keys_out.clear();
    window.keys_held = false;
    window.keys_of_design = 0;
    window.enter_later = None;
    window.escape_later = false;
    window.answer_later = None;
}

/// What the card's own OK, Apply or Cancel does now (`clicked`: this frame's click on one). A key
/// of the same input batch that still has to run (an Undo of the design) comes first, as the main
/// window's shortcuts run before a docked card reads its click: the click waits for it, so OK
/// meets the design the Undo leaves (#34244 review).
pub(crate) fn answer(window: &mut DialogWindow, clicked: crate::ui_kit::Action) -> crate::ui_kit::Action {
    use crate::ui_kit::Action;
    if keys_wait(window) {
        if clicked != Action::None {
            window.answer_later = Some(clicked);
        }
        return Action::None;
    }
    let waited = window.answer_later.take().unwrap_or_default();
    if clicked == Action::None { waited } else { clicked }
}

/// Whether an OK asked for waits for the keys pressed before it ([`answer`]).
pub(crate) fn ok_waits(window: &DialogWindow) -> bool {
    window.answer_later == Some(crate::ui_kit::Action::Ok)
}

/// Holds an Enter back while keys pressed before it still wait, and says whether it did. One pressed
/// in a field of the window ends the editing there at once, and answers the dialog after those keys,
/// with the Shift it was pressed with, as an Enter pressed outside a field does (#34244 review).
/// `accepted`: a field took it.
pub(crate) fn hold_enter(window: &mut DialogWindow, keys: &mut Keys, accepted: &mut bool) -> bool {
    let held = !window.keys_out.is_empty() && (std::mem::take(&mut keys.enter) | std::mem::take(accepted));
    if held {
        window.enter_later = Some(keys.enter_shift);
    }
    held
}

/// Another design's tab comes to the front: the window's showing ends, and the keys it queued
/// belong to the design they were pressed in, so they run nothing. The dialog itself may be kept
/// for the way back, still to be confirmed, so the status line says that they did nothing (#34244
/// review).
pub(crate) fn leave_design(app: &mut SolveApp) {
    // An Enter left by a dialog that has closed since is nobody's, and nothing to report.
    let shown = app.dialog.as_ref().is_some_and(|d| shows(&app.dialog_window, d));
    if !app.dialog_window.keys_out.is_empty() || shown && answers_wait(&app.dialog_window) {
        say_keys_dropped(app);
    }
    end_showing(&mut app.dialog_window);
}

fn say_keys_dropped(app: &mut SolveApp) {
    let text = crate::tr!(app, "ui.dialog_window_keys_dropped").to_owned();
    app.set_status(text, false);
}

/// Drops the keys the window queued: an input owner of the main window (a popup, an inline
/// editor, the chat, a modal) refuses them, as it refuses the main window's own shortcuts. Keys that
/// this pass met and that wait for a change still being worked out were not refused, and stay
/// (#34244 review).
pub(crate) fn drop_keys(app: &mut SolveApp) {
    let held = std::mem::take(&mut app.dialog_window.keys_held);
    // An Enter whose keys have run waits for the dialog, which is drawn after this.
    if !held && !app.dialog_window.keys_out.is_empty() {
        clear_keys(&mut app.dialog_window);
    }
}

/// [`run_keys`] where the dialog the app holds now is the window's (a design view's pass, with its
/// own design selected): otherwise the keys stay queued for the pass of the design that holds it.
/// A modal card of this window or of the main one drops them, as the main window's pass drops its
/// own: an Undo that waits for a change must not run under the card, nor once it closes. So does the
/// command palette, while it holds the keys (#34244 review), and the Shortcuts page while it waits
/// for a key: that key is the one being bound, and must not run the command it had.
pub(crate) fn run_keys_of_held(app: &mut SolveApp, ctx: &egui::Context) {
    if (crate::viewport_status::enabled(app) && app.ui.palette_open) || crate::keymap::capturing(app) {
        clear_keys(&mut app.dialog_window);
        return;
    }
    if app.dialog_window.keys_out.is_empty() || !app.dialog.as_ref().is_some_and(|d| shows(&app.dialog_window, d)) {
        return;
    }
    if crate::ui_kit::Container::modal_input_blocked_here_or_root(ctx) {
        clear_keys(&mut app.dialog_window);
        return;
    }
    run_keys(app, ctx);
}

/// Runs the dialog commands bound to keys pressed in the dialog's window (Dialog OK, Undo and
/// Redo of the design), and Save and Save As, once the dialog is back in the app: a key the main
/// window would have run for the docked card does the same from the window. Keys whose dialog has closed or left
/// the window since, or that meet an open popup or menu, are dropped, as the main window's
/// shortcuts skip them. With no key waiting nothing is touched: an Enter or a click that waits for
/// its dialog may belong to a design shown in a window of its own, while this pass holds another
/// design (#34244 review).
pub(crate) fn run_keys(app: &mut SolveApp, ctx: &egui::Context) {
    // What reached the window since its last pass: Pop Out Dialog run by the main window waits for it.
    if app.dialog.as_ref().is_some_and(|d| shows(&app.dialog_window, d)) {
        app.dialog_window.click_held |= unread_answer(ctx);
    }
    app.dialog_window.keys_held = false;
    // The window's dialog is of a design shown in a window of its own, whose pass runs its keys
    // ([`run_keys_of_held`]): this pass holds another design and leaves them. Bringing another
    // design to the front drops them ([`leave_design`]).
    if of_design_beside(app) {
        app.dialog_window.keys_held = true;
        return;
    }
    let keys = std::mem::take(&mut app.dialog_window.keys_out);
    if keys.is_empty() {
        return;
    }
    let Some(opened) = app.dialog.as_ref().filter(|d| shows(&app.dialog_window, d)).map(|d| d.opened) else {
        // The window's dialog is not the one the app holds now (another design's tab is in
        // front): its keys must not edit this design, and the status line says why they did
        // nothing (#34244 review).
        say_keys_dropped(app);
        clear_keys(&mut app.dialog_window);
        return;
    };
    if egui::Popup::is_any_open(ctx) || crate::ui_kit::Menu::any_open(ctx) {
        clear_keys(&mut app.dialog_window);
        return;
    }
    let save_key = |shift| crate::keymap::key_name(egui::Key::S, egui::Modifiers { shift, ..egui::Modifiers::COMMAND });
    // Dialog OK, Dialog Apply and Pop Out meet the dialog they were pressed for: once an earlier key has
    // answered, closed, docked or replaced it (a design Undo can close a feature editor), they
    // are dropped.
    let still = |app: &SolveApp| app.dialog.as_ref().is_some_and(|d| d.opened == opened && shows(&app.dialog_window, d));
    let mut ended = false;
    let mut of_design = std::mem::take(&mut app.dialog_window.keys_of_design);
    let mut keys = keys.into_iter();
    while let Some(key) = keys.next() {
        let designs = of_design > 0;
        of_design = of_design.saturating_sub(1);
        // A two-key shortcut (#12190) as in the main window: its first key waits, the second one
        // completes it, and a key that completes none ends the wait and does what it does alone
        // (#34244 review).
        let key = match crate::keymap::take_first(app).map(|first| format!("{first} {key}")) {
            Some(both) if !crate::keymap::commands_for(app, &both).is_empty() => both,
            _ => key,
        };
        // An Escape is queued only to end that wait, in its place among the keys.
        if key == crate::keymap::key_name(egui::Key::Escape, egui::Modifiers::NONE) {
            continue;
        }
        if crate::keymap::firsts_of(app, &COMMANDS).contains(&key) {
            crate::keymap::wait_for_second(app, key, ctx.input(|i| i.time));
            ctx.request_repaint();
            continue;
        }
        // Save and Save As have fixed keys, before the keymap, as in the main window: saving must
        // not need a click there first (#34244 review). An editing embed's host saves by itself.
        // They are the design's, not the dialog's: they also run after a key that ended it, as
        // the main window's shortcuts go on to them after Dialog OK.
        if let Some(save_as) = [false, true].into_iter().find(|shift| key == save_key(*shift)) {
            if app.embed_editor || !crate::toolbar::design_shown(app) {
                continue;
            }
            if save_as {
                crate::toolbar::save_as(app);
            } else {
                crate::toolbar::save(app);
            }
            continue;
        }
        let commands = match COMMANDS.iter().find(|id| **id == key) {
            // The menu bar names its command, whatever keys that is on ([`choose_there`]).
            Some(id) => vec![*id],
            None => crate::keymap::commands_for(app, &key),
        };
        // Save All is the designs', as Save is.
        if commands.contains(&"file.save_all") {
            if !app.embed_editor {
                app.start("file.save_all");
            }
            continue;
        }
        let Some(id) = COMMANDS.into_iter().find(|id| commands.contains(id)) else { continue };
        // Undo and Redo step the dialog's own drags and picks first, as in the window: an earlier
        // key of the queue may have made the step this one finds.
        let back = match id {
            "edit.undo" => Some(true),
            "edit.redo" => Some(false),
            _ => None,
        };
        if let Some(back) = back
            && !designs
            && app.dialog.as_mut().is_some_and(|d| d.opened == opened && crate::dialog_drag_undo::step(d, back))
        {
            continue;
        }
        // The design's Undo and Redo run to their end here, as Ctrl+Z does for the docked card: a
        // later OK of the queue must meet the design they leave, not one still being worked out
        // beside the window. Like Save they also run after a key that ended the dialog, as the main
        // window's do after Dialog OK: a Save later in the queue must not keep the edit they take
        // back (#34244 review).
        //
        // A change asked for before it and still being worked out comes first, as for the docked card:
        // undone at once, the step before that change would go and the change would start again on what
        // is left. The key waits here with those after it, so none of them overtakes it.
        if let Some(back) = back {
            if !ended && (app.deferred.is_some() || !app.deferred_queue.is_empty()) {
                // From here on it is the design's, and so is the same key pressed again behind it, as the
                // docked card queues both for the design at once. One that comes after a pick made
                // meanwhile takes that pick back.
                let again = keys.as_slice().iter().take_while(|next| **next == key).count();
                let waited = if crate::dialog_drag_undo::offers(app, back) { of_design } else { again };
                app.dialog_window.keys_of_design = 1 + waited;
                app.dialog_window.keys_out = std::iter::once(key).chain(keys).collect();
                app.dialog_window.keys_held = true;
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            app.undo_or_redo(id);
            continue;
        }
        ended |= !still(app);
        if ended {
            continue;
        }
        app.start(id);
        ended = true;
    }
    if app.dialog_window.dock_later && still(app) {
        // Pop Out Dialog waits for a click or an Enter of the same input batch: that is given to the
        // dialog now that the keys have run, and the dialog docks after it.
        ctx.request_repaint();
    } else if ended || !still(app) {
        // Dialog OK only asks for the answer: the dialog is still there, and a click on its Cancel or
        // Apply of the same batch reaches it with that, as in a docked card (#34244 review). So does
        // an Enter with its Shift, which makes an extrusion a new body, and an Escape, which empties the
        // places collected in the dialog before it closes it.
        let clicked = app.dialog_window.answer_later.filter(|_| still(app));
        let enter = app.dialog_window.enter_later.filter(|_| still(app));
        let escape = app.dialog_window.escape_later && still(app);
        clear_keys(&mut app.dialog_window);
        app.dialog_window.answer_later = clicked;
        app.dialog_window.enter_later = enter;
        app.dialog_window.escape_later = escape;
        if clicked.is_some() || enter.is_some() || escape {
            ctx.request_repaint();
        }
    }
}

/// `ui.dialog_pop_out`: moves the open dialog into its own window, or docks it back. Refused, with
/// the reason on the status line, when no dialog that can move is open; a host without native
/// windows is found where the dialog is drawn ([`keep_docked`]).
pub(crate) fn toggle(app: &mut SolveApp) {
    let refused = match app.dialog.as_ref() {
        None => Some(crate::tr!(app, "ui.dialog_pop_out_none")),
        Some(d) if !movable(&d.kind) => Some(crate::tr!(app, "ui.dialog_pop_out_stays")),
        // As the header's button: an OK, Apply or Cancel accepted before it reaches the dialog first.
        Some(d) => {
            press_button(&mut app.dialog_window, d.opened);
            None
        }
    };
    if let Some(text) = refused.map(str::to_owned) {
        app.set_status(text, false);
    }
}

/// Whether `d` is drawn in its own window this frame. Until the system has opened the window the
/// card stays docked, as eframe cannot draw into a window it failed to make. A dialog moved out
/// where no native window can open (the web build, or a host that draws every viewport inside the
/// main one), or whose window has not opened in [`OPEN_SECONDS`], docks back, and the status line
/// says why. `size` is the card's last size, for the window's first frame.
pub(crate) fn ready(app: &mut SolveApp, ctx: &egui::Context, d: &Dialog, title: &str, size: Option<egui::Vec2>) -> bool {
    if !shows(&app.dialog_window, d) {
        // With a dialog in its own window, a docked one drawn here is another design's (kept open
        // across a tab switch): the popped dialog's opening time and focus stay; its own end or
        // change clears them ([`end_showing`]).
        if app.dialog_window.popped.is_none() {
            app.dialog_window.opening = None;
            app.dialog_window.focus_next = None;
        }
        return false;
    }
    let text = if !available(ctx) {
        crate::tr!(app, "ui.dialog_pop_out_unavailable")
    } else {
        match opens(&mut app.dialog_window, ctx, title, size) {
            Opening::Open => return true,
            Opening::Waiting => return false,
            Opening::Failed => crate::tr!(app, "ui.dialog_pop_out_failed"),
        }
    };
    let text = text.to_owned();
    flip(&mut app.dialog_window, d.opened);
    app.dialog_window.opening = None;
    app.set_status(text, false);
    false
}

/// Where the window's opening stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opening {
    Open,
    Waiting,
    Failed,
}

/// Asks the system for the window, hidden, until it reports one ([`ui_kit::panel_runtime::has_os_window`]),
/// as the panels' windows are opened.
#[cfg(not(target_arch = "wasm32"))]
fn opens(window: &mut DialogWindow, ctx: &egui::Context, title: &str, size: Option<egui::Vec2>) -> Opening {
    let id = viewport();
    let now = ctx.input(|i| i.time);
    let pass = ctx.cumulative_pass_nr();
    if window.asked.is_some_and(|at| pass.saturating_sub(at) > ASK_GAP_PASSES) {
        window.opening = None;
        window.placed = false;
    }
    window.asked = Some(pass);
    if crate::ui_kit::panel_runtime::has_os_window(ctx, id) {
        window.opening = None;
        return Opening::Open;
    }
    if now - *window.opening.get_or_insert(now) >= OPEN_SECONDS {
        return Opening::Failed;
    }
    let builder = builder(window, title, size.unwrap_or(FIRST_SIZE), ctx.viewport_id()).with_visible(false);
    ctx.show_viewport_deferred(id, builder, |_, _| {});
    ctx.request_repaint_after(std::time::Duration::from_millis(30));
    Opening::Waiting
}

/// The web build opens no native window ([`available`] is false there, so this is not reached).
#[cfg(target_arch = "wasm32")]
fn opens(_window: &mut DialogWindow, _ctx: &egui::Context, _title: &str, _size: Option<egui::Vec2>) -> Opening {
    Opening::Failed
}

/// Gives the keyboard to the window's form field `id` in its next frame, `length` characters
/// selected ([`select_field`]), and the window the system's focus so the typing reaches it.
pub(crate) fn focus_field(window: &mut DialogWindow, id: egui::Id, length: usize) {
    window.focus_next = Some((id, length));
}

/// The window's builder: titled after the dialog, owned by the main window, at its last place the
/// first frame it shows.
fn builder(window: &DialogWindow, title: &str, size: egui::Vec2, owner: egui::ViewportId) -> egui::ViewportBuilder {
    let builder =
        crate::window_chrome::popout_viewport(egui::ViewportBuilder::default(), owner).with_title(title).with_resizable(false).with_visible(true);
    if window.placed {
        return builder;
    }
    let builder = builder.with_inner_size(size);
    match window.place.filter(|p| usable_place(*p)) {
        Some(place) => builder.with_position(place),
        None => builder,
    }
}

/// A remembered place that still makes sense: finite, and not far off any screen a system reports.
fn usable_place(p: egui::Pos2) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 100_000.0 && p.y.abs() <= 100_000.0
}

/// The card's size, no taller than the screen the window is on less room for its title bar and a
/// taskbar: a card measured on a taller monitor would otherwise open with its keys below the edge
/// of a shorter one, and the window is not resizable. Its body scrolls within the window's height.
/// The height the card has in its window, `view` the main window's: no taller than the window
/// may grow on its monitor ([`on_screen`]), so a tall card scrolls inside it and its footer
/// stays in the window (#34244 review).
pub(crate) fn room_height(window: &DialogWindow, view: f32) -> f32 {
    on_screen(egui::vec2(0.0, view), window.monitor).y
}

/// The form field the window gives the keyboard in its next frame, while one waits (a modal
/// card over the window holds it back): the dialog's focused value field until it is given.
pub(crate) fn pending_focus(window: &DialogWindow) -> Option<egui::Id> {
    window.focus_next.map(|(id, _)| id)
}

fn on_screen(card: egui::Vec2, monitor: Option<egui::Vec2>) -> egui::Vec2 {
    match monitor.filter(|m| m.y.is_finite() && m.y > 0.0) {
        Some(m) => egui::vec2(card.x, card.y.min(m.y * 0.85)),
        None => card,
    }
}

/// The size the window is asked to take, when the card's differs from the window's by more than
/// a point: none while they agree, so the system's rounding of a fractional size does not make
/// the window chase it frame after frame.
fn resize_to(card: egui::Vec2, inner: Option<egui::Vec2>) -> Option<egui::Vec2> {
    let card = card.round();
    let differs = inner.is_none_or(|inner| (inner - card).abs().max_elem() > 1.0);
    (differs && card.x >= 1.0 && card.y >= 1.0).then_some(card)
}

/// Draws the dialog's card in its own window: `draw` shows the card in the context it is given
/// (the window's) and returns its rect there. `size` is the card's last size, for the first frame.
/// Returns what `draw` returned in the window's last pass and the keys pressed in the window.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn show<R: Default>(
    window: &mut DialogWindow,
    blur: &mut crate::blur::State,
    ctx: &egui::Context,
    (title, size): (&str, Option<egui::Vec2>),
    chords: &Chords,
    mut draw: impl FnMut(&egui::Context) -> (R, Option<egui::Rect>),
) -> (R, Keys) {
    // The window exists (`opens` waited for it): the remembered place went into the request that
    // made it, and is not asked again, so a place the runner refused stays refused.
    window.placed = true;
    let builder = builder(window, title, size.unwrap_or(FIRST_SIZE), ctx.viewport_id());
    // An Enter bound to Dialog OK or Pop Out Dialog runs that command, a bare Enter or Shift+Enter
    // too while no field has the keyboard; unbound they stay the dialog's (#18455), and in a field
    // a bare or Shift+Enter stays the field's.
    let command_enter = |key: egui::Key, m: egui::Modifiers, field: bool| {
        key == egui::Key::Enter && (!field || m.ctrl || m.alt || m.command || m.mac_cmd) && chords.commands.contains(&crate::keymap::key_name(key, m))
    };
    // Whether `name` begins a two-key shortcut (#12190), or completes the one that `before` began.
    let begins = |name: &str| chords.pairs.iter().any(|pair| pair.split_once(' ').is_some_and(|(first, _)| first == name));
    let completes = |before: Option<&str>, name: &str| {
        chords.pairs.iter().any(|pair| pair.split_once(' ').is_some_and(|(first, second)| Some(first) == before && second == name))
    };
    let mut keys = Keys::default();
    let mut close = false;
    // egui runs the window's UI once per pass: a pass a layout change discards is followed by
    // another, so the card is drawn in each, and the keys of every pass count (only the first has
    // input).
    let out = ctx.show_viewport_immediate(viewport(), builder, |ui, class| {
        // A window drawn inside the main one shares its frame; a native one begins its own.
        let _blur = (class != egui::ViewportClass::EmbeddedWindow).then(|| blur.begin(ui.ctx()));
        let ctx = ui.ctx().clone();
        let chosen = std::mem::take(&mut window.menu_keys);
        if !chosen.is_empty() {
            ctx.input_mut(|i| i.events.extend(chosen));
        }
        let commands = std::mem::take(&mut window.menu_commands);
        if !chords.blocked {
            window.keys_out.extend(commands.into_iter().map(str::to_owned));
        }
        // While something else holds the app's input (Keyboard Shortcuts waiting for the key to
        // bind, a modal card), an Enter or Escape pressed here is not the dialog's: neither the
        // form, its footer nor the reading below sees it (#34244 review).
        if chords.blocked {
            ctx.input_mut(|i| {
                let answers = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Enter | egui::Key::Escape, pressed: true, .. });
                i.events.retain(|e| !answers(e));
            });
        }
        // While the first key of a two-key shortcut waits, what ends the wait in the main window ends
        // it here too, and an Escape does nothing else (#34244 review).
        keys.ends_wait |= chords.first.is_some() && (crate::keymap::input_ends_wait(&ctx) || take_escape(&ctx));
        let first = chords.first.as_deref().filter(|_| !keys.ends_wait);
        // A press here ends a text selection of the main window (the Assistant's transcript), as a
        // press outside the chat there does, so a later Copy there copies the model's selection.
        // Before the card is drawn: egui forgets the selections of all windows at once, and a
        // double-click on a label of the card selects its word as the card is drawn. A press with
        // Shift extends a selection, so it ends none (#34244 review).
        if ctx.input(|i| i.pointer.any_pressed() && !i.modifiers.shift) {
            ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
        }
        if !chords.blocked
            && let Some((id, length)) = window.focus_next.take()
        {
            select_field(&ctx, id, length);
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        crate::save_typed::hand_back(&ctx, chords.box_left);
        // The window's fields take completion keys (Ctrl+Space, Enter on a suggestion) from its own
        // input, as the main window's fields do from theirs.
        crate::expression_complete::begin_frame(&ctx);
        // Typing forgets the handle drags before Undo is read, as the main window's tracker does.
        let typed = crate::dialog_drag_undo::typed(&ctx);
        // Undo and Redo first, as the main window takes them before its fields (#22838).
        let popup = egui::Popup::is_any_open(&ctx) || crate::ui_kit::Menu::any_open(&ctx);
        // Not while the primary button is held in the window: the docked tracker refuses a step
        // under a press, and the chord then goes nowhere (#34244 review).
        let held = ctx.input(|i| i.pointer.primary_down());
        // A pick of the window (Apply to N) is a click on a button, which takes the keyboard
        // from any field: a release in an edited value field picks nothing, and its Ctrl+Z
        // stays the field's text undo (#34244 review).
        let released = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) && ctx.memory(|m| m.focused().is_none());
        let mut before = first.map(str::to_owned);
        let step = (!typed && !chords.blocked && !popup && !held)
            .then(|| {
                crate::dialog_drag_undo::pressed(&ctx, chords.value_focus, |key| {
                    if begins(key) {
                        before = Some(key.to_owned());
                    }
                    // The second key of a two-key shortcut is that shortcut's ([`run_keys`]).
                    if completes(before.as_deref(), key) {
                        None
                    } else if chords.undo.iter().any(|k| k == key) || (released && chords.undo_after_click.iter().any(|k| k == key)) {
                        Some(true)
                    } else if chords.redo.iter().any(|k| k == key) {
                        Some(false)
                    } else {
                        None
                    }
                })
            })
            .flatten();
        keys.ends_wait |= first.is_some() && step.is_some();
        // The other keys, while no field or popup has the keyboard, are the app's shortcuts' to
        // run, in the main window's next frame, which is asked for here: the press and release
        // may both be handled before it, and nothing else would wake it.
        // With a field holding the keyboard, only an Enter bound with a modifier is the app's, and with
        // the dialog's value field Dialog OK and Dialog Apply on a key that types nothing there.
        // A frame whose press stepped the dialog's history passes on no other, as the docked
        // card's history pass returns after its step: a Redo queued after an Undo would restore
        // the drag the Undo took back.
        if step.is_none() && !chords.blocked && !popup && !held {
            let focused = ctx.memory(|m| m.focused());
            let field = focused.is_some();
            let confirms = |c: &crate::keymap::ChordKey| {
                focused == chords.value_focus
                    && crate::dialogs::confirms_from_value(c)
                    && chords.confirm.contains(&crate::keymap::key_name(c.key, c.raw))
            };
            // The key pressed before, which may be the first one of a two-key shortcut.
            let mut before = window.keys_out.last().cloned().or_else(|| first.map(str::to_owned));
            let mut escapes = 0;
            let presses = ctx.input(|i| {
                crate::keymap::chord_keys(i)
                    .into_iter()
                    .filter(|c| {
                        let name = crate::keymap::key_name(c.key, c.modifiers);
                        let waits = before.as_deref().is_some_and(|key| Some(key) == first || begins(key));
                        // A first key held down is one press, also once a modifier of its chord is let
                        // go, and a modifier pressed for the second is no key by itself.
                        if !field && ((c.repeat && (waits || begins(&name))) || (waits && crate::keymap::is_modifier(c.key))) {
                            return false;
                        }
                        let second = !field && completes(before.as_deref(), &name);
                        // An Escape right after a first key ends its wait and does nothing else, so it
                        // takes its place among the keys: one after it must not complete the shortcut.
                        let ends = !field && waits && !second && c.key == egui::Key::Escape;
                        escapes += usize::from(ends && c.pressed);
                        // Undo, Redo and Save on their own keys repeat while held, as in the main
                        // window; any other key's repeats are the keymap's to skip.
                        let history = matches!(c.key, egui::Key::Z | egui::Key::Y);
                        let repeats = c.modifiers.command && (history || (c.key == egui::Key::S && !c.modifiers.alt));
                        let taken = c.pressed
                            && !(c.repeat && chords.once && !repeats)
                            && if field {
                                command_enter(c.key, c.modifiers, true) || confirms(c)
                            } else {
                                second || ends || !matches!(c.key, egui::Key::Enter | egui::Key::Escape) || command_enter(c.key, c.modifiers, false)
                            };
                        if taken {
                            before = Some(name);
                        }
                        taken
                    })
                    .collect::<Vec<_>>()
            });
            // Nor is an Escape that ends the wait for a second key the dialog's.
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    let ended = escapes > 0 && matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. });
                    escapes -= usize::from(ended);
                    !ended
                });
            });
            // A bound Enter is its command's alone: the form and its footer must not apply too. So is any key
            // a command takes from a field.
            for c in presses.iter().filter(|c| field || c.key == egui::Key::Enter) {
                ctx.input_mut(|i| i.consume_key(c.raw, c.key));
            }
            let names: Vec<String> = presses.iter().map(|c| crate::keymap::key_name(c.key, c.modifiers)).collect();
            if !names.is_empty() {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            window.keys_out.extend(names);
            // A bare Enter and an Escape come after the keys that wait: the form and its footer do not
            // see them now, and the dialog gets them below once those have run.
            if !field && !window.keys_out.is_empty() {
                ctx.input_mut(|i| {
                    i.events.retain(|e| match e {
                        egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } => {
                            window.enter_later = Some(modifiers.shift);
                            false
                        }
                        egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => {
                            window.escape_later = true;
                            false
                        }
                        _ => true,
                    });
                });
            }
        }
        // The window's Enter before the form draws: a field that takes it removes the event.
        let enter_before = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } => Some(modifiers.shift),
                _ => None,
            })
        });
        let (out, card) = draw(&ctx);
        window.value_out = chords.value_out.get();
        let focused = ctx.memory(|m| m.focused());
        let (enter, escape, outer, inner, closing, monitor) = ctx.input(|i| {
            let enter = i.events.iter().find_map(|e| match e {
                egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. }
                    if !command_enter(egui::Key::Enter, *modifiers, focused.is_some()) =>
                {
                    Some(modifiers.shift)
                }
                _ => None,
            });
            let viewport = i.viewport();
            (enter, i.key_pressed(egui::Key::Escape), viewport.outer_rect, viewport.inner_rect, viewport.close_requested(), viewport.monitor_size)
        });
        if monitor.is_some() {
            window.monitor = monitor;
        }
        if let Some(size) = card.and_then(|card| resize_to(on_screen(card.size(), monitor), inner.map(|r| r.size()))) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        }
        if let Some(outer) = outer {
            window.place = Some(outer.min);
        }
        // A bare Enter applies, as in the docked card; one typed into a field is the field's.
        keys.enter |= enter.is_some() && focused.is_none();
        keys.enter_shift |= enter.or(enter_before) == Some(true);
        keys.enter_pressed |= enter.or(enter_before).is_some();
        // An Escape a popup or menu of the window takes closes that alone, as in the docked card.
        keys.escape |= escape && !popup;
        keys.step = keys.step.or(step);
        keys.focused = focused;
        let clicked = ctx.input(|i| i.pointer.any_pressed());
        keys.clicked |= clicked;
        keys.typed |= typed;
        keys.active = ctx.input(|i| i.viewport().focused == Some(true));
        window.edit = keys.active.then(|| crate::edit_clipboard::window_menu(&ctx));
        close |= closing;
        out
    });
    window.click_held = unread_answer(ctx);
    // The Enter whose earlier keys have run since is this frame's.
    if window.keys_out.is_empty()
        && let Some(shift) = window.enter_later.take()
        && !chords.blocked
    {
        (keys.enter, keys.enter_pressed, keys.enter_shift) = (true, true, shift);
    }
    // An Enter that completed no two-key shortcut answers the dialog, and ends the wait.
    keys.ends_wait |= chords.first.is_some() && keys.enter;
    // An Escape comes after the keys that wait, and is this frame's once they have run.
    if window.keys_out.is_empty() {
        keys.escape |= std::mem::take(&mut window.escape_later) && !chords.blocked;
    } else if std::mem::take(&mut keys.escape) {
        window.escape_later = true;
    }
    if window.enter_later.is_some() || window.escape_later {
        ctx.request_repaint();
    }
    // The system's close button docks the dialog back; the command goes on. While a modal card of
    // the app waits for its answer it does nothing, as the dialog's own buttons do, and one pressed
    // before the card opened waits for that answer (#34244 review).
    if (close || window.dock_later) && !crate::ui_kit::Container::modal_input_blocked_here_or_root(ctx) {
        window.dock_later = docking_waits(window);
        if window.dock_later {
            // A click that waited goes to the dialog in this frame, after this: it docks in the next. So does
            // the value of a field to a save.
            ctx.request_repaint();
        } else {
            window.popped = None;
            end_showing(window);
        }
    }
    (out, keys)
}

/// Takes an Escape out of `ctx`'s input when it is the first key pressed there, a modifier aside.
#[cfg(not(target_arch = "wasm32"))]
fn take_escape(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        let first = i.events.iter().position(|e| matches!(e, egui::Event::Key { key, pressed: true, .. } if !crate::keymap::is_modifier(*key)));
        let escape = first.filter(|at| matches!(i.events.get(*at), Some(egui::Event::Key { key: egui::Key::Escape, .. })));
        escape.map(|at| i.events.remove(at)).is_some()
    })
}

/// Gives the field `id` of `ctx`'s window the keyboard with its first `length` characters
/// selected, so a value typed after a pick replaces it.
pub(crate) fn select_field(ctx: &egui::Context, id: egui::Id, length: usize) {
    ctx.memory_mut(|memory| memory.request_focus(id));
    if let Some(mut state) = egui::text_edit::TextEditState::load(ctx, id) {
        let all = egui::text_selection::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(length));
        state.cursor.set_char_range(Some(all));
        state.store(ctx, id);
    }
}

/// The web build has no native windows ([`available`] is false there): the card is drawn docked.
#[cfg(target_arch = "wasm32")]
pub(crate) fn show<R>(
    _window: &mut DialogWindow,
    _blur: &mut crate::blur::State,
    ctx: &egui::Context,
    _title: (&str, Option<egui::Vec2>),
    _chords: &Chords,
    mut draw: impl FnMut(&egui::Context) -> (R, Option<egui::Rect>),
) -> (R, Keys) {
    (draw(ctx).0, Keys::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window follows the card's size only when they differ by more than a point: the
    /// system's rounding of a fractional size must not make it resize on every frame.
    #[test]
    fn the_window_follows_the_card_but_not_the_systems_rounding() {
        let card = egui::vec2(360.4, 480.6);
        assert_eq!(resize_to(card, None), Some(egui::vec2(360.0, 481.0)), "a new window takes the card's size");
        assert_eq!(resize_to(card, Some(egui::vec2(361.0, 480.0))), None, "within a point: left as it is");
        assert_eq!(resize_to(card, Some(egui::vec2(360.0, 420.0))), Some(egui::vec2(360.0, 481.0)), "a grown card grows the window");
        assert_eq!(resize_to(egui::vec2(0.0, 480.0), None), None, "no card measured yet");
    }

    /// A place a window had on a screen that is gone, or a broken one, is not reused.
    #[test]
    fn only_a_sensible_remembered_place_is_reused() {
        assert!(usable_place(egui::pos2(-1920.0, 40.0)), "a screen left of the main one");
        assert!(!usable_place(egui::pos2(f32::NAN, 40.0)));
        assert!(!usable_place(egui::pos2(1.0e6, 40.0)));
    }

    /// Pressing the button again docks the same dialog back; a new opening starts docked.
    #[test]
    fn the_button_moves_one_opening_out_and_back() {
        let mut window = DialogWindow::default();
        flip(&mut window, 7);
        assert_eq!(window.popped, Some(7));
        flip(&mut window, 7);
        assert_eq!(window.popped, None);
        flip(&mut window, 7);
        flip(&mut window, 8);
        assert_eq!(window.popped, Some(8), "the dialog open now moves out, not the one before");
    }

    fn status(h: &crate::scenario::Harness) -> Option<&str> {
        h.app.status.as_ref().map(|(text, _, _)| text.as_str())
    }

    /// With no dialog open, Pop Out Dialog says so on the status line and changes nothing.
    #[test]
    fn pop_out_without_a_dialog_says_so() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.start("ui.dialog_pop_out");
        h.frames(1);
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_none")));
        assert_eq!(h.app.dialog_window.popped, None);
    }

    /// Where every window is drawn inside the main one (the web build, an embedded host), the
    /// header offers no button, and the command leaves the dialog docked with the reason shown.
    #[test]
    fn a_dialog_stays_docked_where_no_native_window_can_open() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(true);
        h.app.start("solid.box");
        h.frames(2);
        assert!(solidcraft_ui_registry::handle_at("dialog:window").is_none(), "no button where it cannot work");
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_unavailable")));
        assert_eq!(h.app.dialog_window.popped, None);
        assert!(h.app.dialog.is_some() && h.app.viewport.dialog_rect.is_some(), "still open, docked in the view");
    }

    /// The header's button moves the open dialog into its own window: the command goes on, and the
    /// view no longer keeps clear of a card that is not there. The command docks it back.
    #[test]
    fn the_header_button_moves_the_dialog_out_and_the_command_docks_it_back() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.os_windows.push(viewport());
        h.app.start("solid.box");
        h.frames(2);
        let opened = h.app.dialog.as_ref().map(|d| d.opened);
        assert!(h.app.viewport.dialog_rect.is_some());
        h.step(&serde_json::json!({"click": {"handle": "dialog:window"}})).expect("the header offers the button");
        h.frames(2);
        assert_eq!(h.app.dialog_window.popped, opened, "moved out");
        assert_eq!(h.app.dialog.as_ref().map(|d| d.opened), opened, "the same dialog goes on");
        assert_eq!(h.app.viewport.dialog_rect, None, "the view has no card to keep clear of");
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        assert_eq!(h.app.dialog_window.popped, None, "docked back");
        assert_eq!(h.app.dialog.as_ref().map(|d| d.opened), opened);
        assert!(h.app.viewport.dialog_rect.is_some());
    }

    /// A window the system does not open (#34244 review): until it exists the card stays docked,
    /// never drawn nowhere, and once [`OPEN_SECONDS`] pass without it the dialog docks back with
    /// the reason on the status line. The command goes on all the while.
    #[test]
    fn a_window_the_system_never_opens_leaves_the_card_docked_and_says_so() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.app.start("solid.box");
        h.frames(2);
        let opened = h.app.dialog.as_ref().map(|d| d.opened);
        h.step(&serde_json::json!({"click": {"handle": "dialog:window"}})).expect("the header offers the button");
        h.frames(2);
        assert_eq!(h.app.dialog_window.popped, opened, "asked to move out");
        assert!(h.app.viewport.dialog_rect.is_some(), "docked while the window opens, not drawn nowhere");
        h.frames((OPEN_SECONDS * 60.0) as usize + 2);
        assert_eq!(h.app.dialog_window.popped, None, "docked back");
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_failed")));
        assert_eq!(h.app.dialog.as_ref().map(|d| d.opened), opened, "the command goes on");
        assert!(h.app.viewport.dialog_rect.is_some());
    }

    /// Slow frames do not keep a window that never opens waiting (#34244 review): with each frame
    /// 0.7 s after the last, longer than any pause between two asks of one showing could be
    /// timed in seconds, the opening still gives up after [`OPEN_SECONDS`] and says so. Timed
    /// in seconds, each slow frame started the timeout again and the card waited for ever.
    #[test]
    fn slow_frames_do_not_restart_the_opening_timeout() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.app.start("solid.box");
        h.frames(2);
        h.step(&serde_json::json!({"click": {"handle": "dialog:window"}})).expect("the header offers the button");
        h.frames_at_rest(OPEN_SECONDS * 2.0, 0.7);
        assert_eq!(h.app.dialog_window.popped, None, "docked back");
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_failed")));
    }

    /// The main window of [`in_window`]'s frames, one per test, kept across them as the app's is.
    fn host() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx
    }

    /// Runs one frame of `show` in `ctx` with a window host that draws the window's UI as eframe
    /// does: in a frame of its own with `events`, and again for each pass a layout change discards.
    fn in_window<R: Default>(
        ctx: &egui::Context,
        events: &[egui::Event],
        chords: &Chords,
        window: &mut DialogWindow,
        draw: impl FnMut(&egui::Context) -> (R, Option<egui::Rect>),
    ) -> (R, Keys) {
        in_window_with(ctx, (events, egui::ViewportInfo::default()), |_| {}, chords, window, draw)
    }

    /// [`in_window`] with what the system reports of the window (a press of its close button), and
    /// with `main` drawn in the main window first.
    fn in_window_with<R: Default>(
        ctx: &egui::Context,
        (events, info): (&[egui::Event], egui::ViewportInfo),
        mut main: impl FnMut(&egui::Context),
        chords: &Chords,
        window: &mut DialogWindow,
        draw: impl FnMut(&egui::Context) -> (R, Option<egui::Rect>),
    ) -> (R, Keys) {
        let events = events.to_vec();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let raw = egui::RawInput {
                viewport_id: id,
                viewports: std::iter::once((id, info.clone())).collect(),
                events: events.clone(),
                ..Default::default()
            };
            // Nothing is painted: the frame's texture changes are dropped, as the harness drops them.
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        let mut blur = crate::blur::State::default();
        let (mut draw, mut out) = (Some(draw), None);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            main(ui.ctx());
            if let Some(draw) = draw.take() {
                out = Some(show(window, &mut blur, ui.ctx(), ("Box", None), chords, draw));
            }
        })
        .textures_delta
        .clear();
        out.expect("the frame shows the window")
    }

    fn press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// The card is drawn in the window's own viewport, never in the main window's (#34244
    /// review): a host that drew it embedded in the main window would still set the popped state
    /// the scenario tests check, so this checks the viewport the card's closure runs in.
    #[test]
    fn the_card_draws_in_the_windows_own_viewport() {
        let (drawn_in, _) = in_window(&host(), &[], &Chords::default(), &mut DialogWindow::default(), |ctx| (Some(ctx.viewport_id()), None));
        assert_eq!(drawn_in, Some(viewport()));
        assert_ne!(drawn_in, Some(egui::ViewportId::ROOT));
    }

    /// A pass discarded for a wider label (#34244 review) is followed by another: the card is drawn
    /// in both, the window shows the last one's, and a key of the first pass still counts.
    #[test]
    fn a_discarded_pass_draws_the_card_again_and_keeps_the_first_passs_keys() {
        let mut passes = 0;
        let (shown, keys) =
            in_window(&host(), &[press(egui::Key::Escape, egui::Modifiers::NONE)], &Chords::default(), &mut DialogWindow::default(), |ctx| {
                passes += 1;
                if passes == 1 {
                    ctx.request_discard("a label grew");
                }
                (passes, None)
            });
        assert_eq!(passes, 2, "drawn in each pass");
        assert_eq!(shown, 2, "the last pass is the one shown");
        assert!(keys.escape, "Esc pressed in the first pass is not lost");
    }

    /// Undo pressed in the window (#34244 review) steps the dialog back, as in the main window, and
    /// no field of the card sees it; with nothing to step back, the field gets the key.
    #[test]
    fn undo_in_the_window_steps_the_dialog_before_its_fields_see_it() {
        let ctrl_z = press(egui::Key::Z, egui::Modifiers::COMMAND);
        let undo = crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND);
        for (chords, stepped) in [(Chords { undo: vec![undo], ..Default::default() }, Some(true)), (Chords::default(), None)] {
            let mut seen = false;
            let (_, keys) = in_window(&host(), std::slice::from_ref(&ctrl_z), &chords, &mut DialogWindow::default(), |ctx| {
                seen |= ctx.input(|i| i.key_pressed(egui::Key::Z));
                ((), None)
            });
            assert_eq!(keys.step, stepped);
            assert_eq!(seen, stepped.is_none(), "the field sees the key only when the dialog does not take it");
        }
    }

    /// A frame whose Undo stepped the dialog back passes no other press on to the app (#34244
    /// review): a Redo with nothing to redo, pressed in the same batch, would otherwise be queued
    /// for the design and restore the drag the Undo took back. A frame with no step passes it on.
    #[test]
    fn a_frame_that_steps_the_dialog_queues_no_other_key() {
        let undo = crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND);
        let chords = Chords { undo: vec![undo], ..Default::default() };
        let presses = [press(egui::Key::Y, egui::Modifiers::COMMAND), press(egui::Key::Z, egui::Modifiers::COMMAND)];
        let mut window = DialogWindow::default();
        let (_, keys) = in_window(&host(), &presses, &chords, &mut window, |_| ((), None));
        assert_eq!(keys.step, Some(true), "the Undo steps the dialog back");
        assert!(window.keys_out.is_empty(), "and the Redo is not queued: {:?}", window.keys_out);
        let mut window = DialogWindow::default();
        let (_, keys) = in_window(&host(), &presses[..1], &chords, &mut window, |_| ((), None));
        assert_eq!(keys.step, None);
        assert_eq!(window.keys_out, vec![crate::keymap::key_name(egui::Key::Y, egui::Modifiers::COMMAND)], "a Redo alone is the app's");
    }

    /// (#34244 review) The card's room in its window is held to the height the window may take on
    /// its monitor (85 %), the view's while no monitor is known: on a 1000 point monitor a 1200
    /// point view leaves 850, the footer inside the window; a 600 point view keeps 600. A field
    /// queued for the window's next frame stays the pending focus until the window gives it.
    #[test]
    fn the_cards_room_and_pending_focus_follow_the_window() {
        let mut window = DialogWindow::default();
        assert_eq!(room_height(&window, 1200.0), 1200.0, "no monitor known");
        window.monitor = Some(egui::vec2(1600.0, 1000.0));
        assert_eq!(room_height(&window, 1200.0), 850.0);
        assert_eq!(room_height(&window, 600.0), 600.0);
        let id = egui::Id::unique("field");
        assert_eq!(pending_focus(&window), None);
        focus_field(&mut window, id, 3);
        assert_eq!(pending_focus(&window), Some(id));
    }

    /// A field the main window asks to focus (a value after a pick, #34244 review) takes the
    /// keyboard in the dialog's window, where it is, and the main window learns it holds it.
    #[test]
    fn a_field_asked_to_focus_takes_the_keyboard_in_the_window() {
        let field = egui::Id::unique("dialog value");
        let mut window = DialogWindow::default();
        let mut text = String::from("10mm");
        let mut card = |ctx: &egui::Context| {
            egui::Area::new(egui::Id::unique("card")).show(ctx, |ui| ui.add(egui::TextEdit::singleline(&mut text).id(field)));
            ((), None)
        };
        let ctx = host();
        // The card is on screen before the pick, as the dialog's is.
        let (_, keys) = in_window(&ctx, &[], &Chords::default(), &mut window, &mut card);
        assert_eq!(keys.focused, None);
        focus_field(&mut window, field, 4);
        let (_, keys) = in_window(&ctx, &[], &Chords::default(), &mut window, &mut card);
        assert_eq!(keys.focused, Some(field));
        assert_eq!(window.focus_next, None, "asked once");
    }

    /// A plugin's picker belongs to the plugin's form (#34244 review): it does not move out, so
    /// the command says why instead of leaving it marked as moved with no window.
    #[test]
    fn a_plugin_picker_stays_docked() {
        assert!(!movable(&Kind::PluginPick { dialog: 1 }));
    }

    /// (#34244 review) The T-spline editor draws no card, only its cage in the view: Pop Out Dialog
    /// says that it stays. Fails without the exception: the editor was marked as moved to a window
    /// that nothing opened.
    #[test]
    fn the_tspline_editor_stays_in_the_view() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.app.run("surface.tspline", serde_json::json!({"size": [60, 60], "spans": [2, 2], "degree": 1})).expect("a T-spline");
        let feature = h.app.session.doc.features.last().map(|f| f.id).expect("its feature");
        crate::tspline_edit::open(&mut h.app, feature);
        h.frames(2);
        assert!(h.app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::TsplineEdit(_))), "the editor is open");
        h.app.start("ui.dialog_pop_out");
        assert!(h.app.dialog.as_ref().is_some_and(|d| !shows(&h.app.dialog_window, d)), "it stays in the view");
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_stays")));
    }

    /// Docking, or the window's close, ends its showing (#34244 review): a field it was to focus
    /// and keys not run yet are dropped, so the next window starts clean.
    #[test]
    fn docking_drops_a_focus_and_keys_left_from_the_window() {
        let mut window = DialogWindow::default();
        flip(&mut window, 3);
        focus_field(&mut window, egui::Id::unique("value"), 2);
        window.keys_out.push("F9".into());
        window.opening = Some(1.9);
        flip(&mut window, 3);
        assert_eq!((window.popped, window.focus_next, window.keys_out.len(), window.opening), (None, None, 0, None));
    }

    /// (#34244 review) Ctrl+S and then Escape in one batch of the window: the Escape waits until the
    /// key has run, and is the dialog's then; alone it is the dialog's at once. Fails when it is
    /// given with the key still queued: the draft closed, and the key was dropped with it.
    #[test]
    fn an_escape_waits_for_the_keys_pressed_before_it() {
        let (save, escape) = (press(egui::Key::S, egui::Modifiers::COMMAND), press(egui::Key::Escape, egui::Modifiers::NONE));
        let (ctx, chords) = (host(), Chords::default());
        let mut window = DialogWindow::default();
        let pass = |window: &mut DialogWindow, events: &[egui::Event]| in_window(&ctx, events, &chords, window, |_| ((), None)).1.escape;
        assert!(pass(&mut window, std::slice::from_ref(&escape)), "nothing waits");
        assert!(!pass(&mut window, &[save, escape]), "Save comes first");
        assert_eq!((window.keys_out.len(), window.escape_later), (1, true));
        assert!(!pass(&mut window, &[]), "still waiting");
        window.keys_out.clear();
        assert!(pass(&mut window, &[]), "Save has run");
        assert!(!pass(&mut window, &[]), "given once");
    }

    /// (#34244 review) The same through the app: the Undo pressed before Escape takes the design's
    /// box back, and then the dialog closes.
    #[test]
    fn the_undo_pressed_before_an_escape_is_the_designs() {
        let mut h = box_dialog_out();
        assert_eq!(h.app.session.doc.features.len(), 1);
        h.app.dialog_window.keys_out.push(crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND));
        h.app.dialog_window.escape_later = true;
        h.frames(3);
        assert!(h.app.session.doc.features.is_empty(), "the box is undone");
        assert!(h.app.dialog.is_none(), "and the dialog cancelled");
    }

    /// (#34244 review) Dock Dialog pressed with a key still queued docks once it has run, and a
    /// click on OK that waited is given to the dialog before the window's close docks it. Fails when
    /// either docks at once, which dropped the key or the click.
    #[test]
    fn docking_waits_for_the_keys_and_the_click_before_it() {
        use crate::ui_kit::Action;
        let ctx = host();
        for header in [true, false] {
            let mut window = DialogWindow::default();
            press_button(&mut window, 3);
            window.keys_out.push("F9".into());
            assert_eq!(answer(&mut window, Action::Ok), Action::None, "the click waits for the key");
            let mut info = egui::ViewportInfo::default();
            if header {
                press_button(&mut window, 3);
            } else {
                info.events.push(egui::ViewportEvent::Close);
            }
            let pass = |window: &mut DialogWindow, info| {
                in_window_with(&ctx, (&[], info), |_| {}, &Chords::default(), window, |_| ((), None));
            };
            pass(&mut window, info);
            assert_eq!((window.popped, window.keys_out.len()), (Some(3), 1), "header: {header}");
            window.keys_out.clear();
            pass(&mut window, egui::ViewportInfo::default());
            assert_eq!(window.popped, Some(3), "the click has not been given yet, header: {header}");
            assert_eq!(answer(&mut window, Action::None), Action::Ok, "header: {header}");
            pass(&mut window, egui::ViewportInfo::default());
            assert_eq!((window.popped, window.dock_later), (None, false), "header: {header}");
        }
        let mut window = DialogWindow::default();
        press_button(&mut window, 3);
        press_button(&mut window, 3);
        assert_eq!(window.popped, None, "with nothing waiting it docks at once");
    }

    /// Text typed in the window forgets the dialog's drags before Undo is read (#34244 review):
    /// a Ctrl+Z after typing is the field's, not a step back over the value typed.
    #[test]
    fn typing_in_the_window_comes_before_its_undo() {
        let undo = crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND);
        let chords = Chords { undo: vec![undo], ..Default::default() };
        let events = [egui::Event::Text("7".into()), press(egui::Key::Z, egui::Modifiers::COMMAND)];
        let (_, keys) = in_window(&host(), &events, &chords, &mut DialogWindow::default(), |_| ((), None));
        assert!(keys.typed);
        assert_eq!(keys.step, None);
    }

    /// A press in the window is reported as a click, not as typing (#34244 review): whether it
    /// picked something is known only on its release, so the press keeps the dialog's earlier
    /// Undo steps (an Apply to N before a Remove from N), and only typing forgets them at once.
    #[test]
    fn a_press_in_the_window_is_a_click_not_typing() {
        let events = [egui::Event::PointerButton {
            pos: egui::pos2(20.0, 20.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }];
        let (_, keys) = in_window(&host(), &events, &Chords::default(), &mut DialogWindow::default(), |_| ((), None));
        assert!(keys.clicked);
        assert!(!keys.typed, "a press alone must not forget the dialog's history");
    }

    /// A key pressed in the window with no field holding the keyboard is kept for the app's
    /// shortcuts; Enter and Esc are the window's own (#34244 review).
    #[test]
    fn keys_pressed_in_the_window_are_kept_for_the_apps_shortcuts() {
        let mut window = DialogWindow::default();
        let (ctx, chords) = (host(), Chords::default());
        in_window(&ctx, &[press(egui::Key::F9, egui::Modifiers::NONE)], &chords, &mut window, |_| ((), None));
        assert_eq!(window.keys_out, vec![crate::keymap::key_name(egui::Key::F9, egui::Modifiers::NONE)]);
        window.keys_out.clear();
        let (_, keys) = in_window(&ctx, &[press(egui::Key::Enter, egui::Modifiers::NONE)], &chords, &mut window, |_| ((), None));
        assert!(keys.enter && window.keys_out.is_empty());
    }

    /// (#34244 review) Undo and then Enter in one input batch, with nothing of the dialog's to
    /// step back: the design's Undo runs in the app's next frame, so the Enter waits for it, unseen
    /// by the form. Given at once, it applied the dialog first and the Undo was dropped with it.
    /// Its own Shift comes with it, and it is given once.
    #[test]
    fn an_enter_waits_for_the_undo_pressed_before_it() {
        let (ctx, chords, mut window) = (host(), Chords::default(), DialogWindow::default());
        let events = [press(egui::Key::Z, egui::Modifiers::COMMAND), press(egui::Key::Enter, egui::Modifiers::SHIFT)];
        let sees = |ctx: &egui::Context| (ctx.input(|i| i.key_pressed(egui::Key::Enter)), None);
        let (seen, keys) = in_window(&ctx, &events, &chords, &mut window, sees);
        assert_eq!((seen, keys.enter, keys.enter_pressed, window.keys_out.len()), (false, false, false, 1), "the Undo is first");
        let (_, keys) = in_window(&ctx, &[], &chords, &mut window, |_| ((), None));
        assert!(!keys.enter, "the Undo has not run yet");
        // The app runs the queue between two frames of the window.
        window.keys_out.clear();
        let (_, keys) = in_window(&ctx, &[], &chords, &mut window, |_| ((), None));
        assert_eq!((keys.enter, keys.enter_shift), (true, true));
        let (_, keys) = in_window(&ctx, &[], &chords, &mut window, |_| ((), None));
        assert!(!keys.enter, "once");
    }

    /// (#34244 review) The system's close button docks the dialog, but not before a key pressed in
    /// the same batch has run, and not at all while a modal card of the main window ("Save
    /// changes?") waits for its answer.
    #[test]
    fn the_windows_close_waits_for_its_keys_and_for_a_modal_card() {
        let closing = || egui::ViewportInfo { events: vec![egui::ViewportEvent::Close], ..Default::default() };
        let (ctx, chords) = (host(), Chords::default());
        let mut window = DialogWindow::default();
        flip(&mut window, 7);
        let ok = [press(egui::Key::F9, egui::Modifiers::NONE)];
        in_window_with(&ctx, (&ok, closing()), |_| {}, &chords, &mut window, |_| ((), None));
        assert_eq!((window.popped, window.keys_out.len()), (Some(7), 1), "the key is still to run");
        window.keys_out.clear();
        in_window(&ctx, &[], &chords, &mut window, |_| ((), None));
        assert_eq!(window.popped, None, "then the dialog docks");

        flip(&mut window, 7);
        let modal = |ctx: &egui::Context| {
            let card = crate::ui_kit::Container::new(ctx, crate::ui_kit::Surface::Window);
            card.modal(egui::Id::unique("save_changes")).show(ctx, |ui| ui.label("Save changes?"));
        };
        for _ in 0..3 {
            in_window_with(&ctx, (&[], closing()), modal, &chords, &mut window, |_| ((), None));
        }
        assert_eq!(window.popped, Some(7), "the modal is answered first");
        for _ in 0..3 {
            in_window(&ctx, &[], &chords, &mut window, |_| ((), None));
        }
        assert_eq!(window.popped, Some(7), "the press under the modal docks nothing later");
        in_window_with(&ctx, (&[], closing()), |_| {}, &chords, &mut window, |_| ((), None));
        assert_eq!(window.popped, None);

        // Pressed with a key that opens the card (Save As, say): the dialog docks after the answer.
        flip(&mut window, 7);
        in_window_with(&ctx, (&ok, closing()), |_| {}, &chords, &mut window, |_| ((), None));
        window.keys_out.clear();
        for _ in 0..3 {
            in_window_with(&ctx, (&[], egui::ViewportInfo::default()), modal, &chords, &mut window, |_| ((), None));
        }
        assert_eq!(window.popped, Some(7), "the modal opened by the key is answered first");
        for _ in 0..3 {
            in_window(&ctx, &[], &chords, &mut window, |_| ((), None));
        }
        assert_eq!(window.popped, None, "and the press is not lost");
    }

    /// (#34244 review) With "a shortcut pressed again ends its tool" the main window's keymap skips
    /// a held key's repeats, so the window queues none either: a Dialog OK or Undo on another key
    /// runs once. Ctrl+Z, Ctrl+Y and Ctrl+S repeat there, and here.
    #[test]
    fn a_held_key_repeats_in_the_window_only_where_it_does_in_the_main_one() {
        let held = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: true, modifiers };
        let events =
            [press(egui::Key::F9, egui::Modifiers::NONE), held(egui::Key::F9, egui::Modifiers::NONE), held(egui::Key::Z, egui::Modifiers::COMMAND)];
        for (once, expected) in [(true, 2), (false, 3)] {
            let mut window = DialogWindow::default();
            in_window(&host(), &events, &Chords { once, ..Default::default() }, &mut window, |_| ((), None));
            assert_eq!(window.keys_out.len(), expected, "once {once}: {:?}", window.keys_out);
        }
    }

    /// A design with one box, and a Box dialog open in its own window.
    fn box_dialog_out() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.os_windows.push(viewport());
        h.app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 20})).expect("a box");
        crate::keymap::bind(&mut h.app, "ui.dialog_ok", "F9", false).expect("F9 is free");
        // The window keeps New Body: these tests are about its keys, and the Cut it would choose
        // over the first box leaves nothing of it.
        h.app.preferences.auto_operation = false;
        h.app.start("solid.box");
        h.frames(2);
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        assert!(h.app.dialog.as_ref().is_some_and(|d| shows(&h.app.dialog_window, d)), "in its own window");
        h
    }

    /// (#34244 review) Undo and Dialog OK in one queue: the Undo has ended when OK is asked for,
    /// also of a design whose steps the app would work out beside the window, so the dialog never
    /// applies to a design that is still changing.
    #[test]
    fn dialog_ok_meets_the_design_the_undo_before_it_left() {
        let mut h = box_dialog_out();
        let undo_depth = h.app.session.undo.len();
        let queue = [crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND), "F9".to_owned()];
        h.app.dialog_window.keys_out.extend(queue);
        // Heavy commands leave the window thread at once, as after a slow one.
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert!(h.app.deferred.is_none(), "the Undo is not left running");
        assert_eq!(h.app.session.undo.len(), undo_depth - 1, "it has run");
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.confirm), "and OK is asked for");
    }

    /// (#34244 review) Pop Out Dialog on a key, pressed with a click on OK in one input batch: the
    /// click waits for the key, and the key for the click. The OK reaches the dialog, which docks
    /// only then. Before, the key docked at once and the click was lost.
    #[test]
    fn pop_out_on_a_key_waits_for_the_answer_clicked_with_it() {
        use crate::ui_kit::Action;
        for clicked in [Action::Ok, Action::Cancel] {
            let mut h = box_dialog_out();
            crate::keymap::bind(&mut h.app, "ui.dialog_pop_out", "F10", false).expect("F10 is free");
            h.app.dialog_window.keys_out.push("F10".into());
            assert_eq!(answer(&mut h.app.dialog_window, clicked), Action::None, "the click waits for the key");
            let ctx = h.ctx.clone();
            run_keys_of_held(&mut h.app, &ctx);
            assert!(h.app.dialog.as_ref().is_some_and(|d| shows(&h.app.dialog_window, d)), "still in its window");
            assert!(h.app.dialog_window.dock_later, "it docks once it is answered");
            assert_eq!(answer(&mut h.app.dialog_window, Action::None), clicked, "the click is not lost");
        }
        // A click its window has not read yet, made after the key, may be on OK too.
        let mut h = box_dialog_out();
        crate::keymap::bind(&mut h.app, "ui.dialog_pop_out", "F10", false).expect("F10 is free");
        let ctx = h.ctx.clone();
        let click = solidcraft_window_gpu::waiting::Waiting { click: true, ..Default::default() };
        solidcraft_window_gpu::waiting::set_waiting(&ctx, viewport(), click);
        h.frames(1);
        h.app.dialog_window.keys_out.push("F10".into());
        run_keys_of_held(&mut h.app, &ctx);
        assert!(h.app.dialog_window.popped.is_some() && h.app.dialog_window.dock_later, "the held click comes first");
        solidcraft_window_gpu::waiting::set_waiting(&ctx, viewport(), Default::default());
        h.frames(1);
        assert_eq!(h.app.dialog_window.popped, None, "read, it lets the dialog dock");
        // One made after the window's last pass is seen too, and so is an Enter or an Escape.
        let key = solidcraft_window_gpu::waiting::Waiting { answer: true, ..Default::default() };
        let typed = solidcraft_window_gpu::waiting::Waiting { typing: true, ..Default::default() };
        let save = solidcraft_window_gpu::waiting::Waiting { key: true, ..Default::default() };
        for unread in [click, key, typed, save] {
            let mut h = box_dialog_out();
            crate::keymap::bind(&mut h.app, "ui.dialog_pop_out", "F10", false).expect("F10 is free");
            let ctx = h.ctx.clone();
            solidcraft_window_gpu::waiting::set_waiting(&ctx, viewport(), unread);
            h.app.dialog_window.keys_out.push("F10".into());
            run_keys_of_held(&mut h.app, &ctx);
            assert!(h.app.dialog_window.popped.is_some() && h.app.dialog_window.dock_later, "{unread:?} comes first");
            // The same where the main window runs the command, with no key from this window.
            let mut h = box_dialog_out();
            let ctx = h.ctx.clone();
            solidcraft_window_gpu::waiting::set_waiting(&ctx, viewport(), unread);
            run_keys(&mut h.app, &ctx);
            toggle(&mut h.app);
            assert!(h.app.dialog_window.popped.is_some() && h.app.dialog_window.dock_later, "{unread:?} comes first there too");
        }
        // With nothing to wait for the key docks at once.
        let mut h = box_dialog_out();
        crate::keymap::bind(&mut h.app, "ui.dialog_pop_out", "F10", false).expect("F10 is free");
        h.app.dialog_window.keys_out.push("F10".into());
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert_eq!(h.app.dialog_window.popped, None);
    }

    /// (#34244 review) While Preferences waits for the key to bind, a press in the dialog's window
    /// is dropped: Dialog OK, held by a design view, does not run on the key being recorded.
    #[test]
    fn a_key_being_recorded_runs_nothing_from_the_dialogs_window() {
        let mut h = box_dialog_out();
        crate::keymap::open_for(&mut h.app, "ui.dialog_pop_out");
        assert!(crate::keymap::capturing(&h.app));
        h.app.dialog_window.keys_out.push("F9".into());
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert!(h.app.dialog_window.keys_out.is_empty());
        assert!(h.app.dialog.as_ref().is_some_and(|d| !d.confirm), "OK is not asked for");
    }

    /// (#34244 review) An Enter or Escape pressed in the dialog's window while Preferences waits for
    /// the key to bind is not the dialog's: the form and its footer do not see it, and it neither
    /// applies nor cancels. Fails without the drop: Enter applied the Box dialog.
    #[test]
    fn an_enter_while_a_key_is_recorded_does_not_answer_the_dialog() {
        let mut h = box_dialog_out();
        let chords = |h: &crate::scenario::Harness| crate::dialog_drag_undo::chords(&h.app, h.app.dialog.as_ref().expect("the Box dialog"));
        let free = chords(&h);
        crate::keymap::open_for(&mut h.app, "ui.dialog_pop_out");
        let recording = chords(&h);
        for key in [egui::Key::Enter, egui::Key::Escape] {
            for (chords, heard) in [(&free, true), (&recording, false)] {
                let events = [press(key, egui::Modifiers::NONE)];
                let sees = |ctx: &egui::Context| (ctx.input(|i| i.key_pressed(key)), None);
                let (seen, keys) = in_window(&host(), &events, chords, &mut DialogWindow::default(), sees);
                assert_eq!((seen, keys.enter || keys.escape), (heard, heard), "{key:?}, recording: {}", !heard);
            }
        }
    }

    /// (#34244 review) Dialog OK's key and a click on Cancel in one batch: the click that waited for
    /// the key reaches the dialog together with it, and Cancel wins, as in a docked card. Fails when
    /// the key, which only asks for OK, takes the click along: the box was made.
    #[test]
    fn a_click_on_cancel_beside_the_ok_key_is_not_lost() {
        let mut h = box_dialog_out();
        h.app.dialog_window.keys_out.push("F9".into());
        h.app.dialog_window.answer_later = Some(crate::ui_kit::Action::Cancel);
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.confirm), "OK is asked for");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            assert!(std::time::Instant::now() < deadline, "the dialog did not close");
            h.frames(1);
        }
        assert_eq!(h.app.session.doc.features.len(), 1, "cancelled: no second box");
        assert_eq!(h.app.dialog_window.answer_later, None);
    }

    /// (#34244 review) Ctrl+Z and Dialog OK pressed in the window while a parameter's change is still
    /// worked out: both wait for it, the Undo then takes that change back, and OK makes its box in the
    /// design this leaves. Fails when the Undo runs at once: it took back the box made before the change,
    /// and the change started again.
    #[test]
    fn an_undo_waits_for_the_change_that_is_worked_out() {
        let mut h = box_dialog_out();
        h.app.run("parameters.add", serde_json::json!({"name": "W", "expression": "40 mm"})).expect("a parameter");
        let made = h.app.run("solid.box", serde_json::json!({"corner": [100, 0, 0], "length": "W", "width": 5, "height": 5}));
        made.expect("a box as long as the parameter");
        let width = |h: &crate::scenario::Harness| h.app.session.doc.params.iter().find(|p| p.name == "W").map(|p| p.expr.clone());
        assert_eq!(width(&h).as_deref(), Some("40 mm"));
        let undo_depth = h.app.session.undo.len();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run_heavy("parameters.change", serde_json::json!({"name": "W", "expression": "50 mm"})).expect("it starts");
        assert!(h.app.deferred.is_some(), "worked out beside the window");
        let queue = [crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND), "F9".to_owned()];
        h.app.dialog_window.keys_out.extend(queue.clone());
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert_eq!((h.app.session.undo.len(), h.app.dialog_window.keys_out.as_slice()), (undo_depth, queue.as_slice()), "both keys wait");
        // The main window's own pass runs them and then drops what an input owner refused: a key
        // that waits for the change was not refused.
        for pass in 1..3 {
            crate::toolbar::shortcuts(&mut h.app, &ctx);
            assert!(h.app.deferred.is_some(), "still worked out");
            assert_eq!(h.app.dialog_window.keys_out.as_slice(), queue.as_slice(), "both keys wait after pass {pass}");
        }
        assert!(h.app.dialog.as_ref().is_some_and(|d| !d.confirm), "OK is not asked for yet");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() || h.app.deferred.is_some() || !h.app.deferred_queue.is_empty() {
            let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
            assert!(refused.is_none() && std::time::Instant::now() < deadline, "OK did not finish: {refused:?}");
            h.frames(1);
        }
        assert_eq!(width(&h).as_deref(), Some("40 mm"), "the change is undone");
        assert_eq!(h.app.session.doc.features.len(), 3, "both boxes stay, and the dialog's is made");
    }

    /// (#34244 review) What an Undo takes back is settled when it is pressed: one that waits for a change of the
    /// design undoes that change, and one pressed twice the step before it too, also when the dialog gets a step
    /// of its own meanwhile. An Undo pressed after that step takes the step back. Fails when a waiting key looks
    /// for a step of the dialog again: it took the later pick back, and the change stayed.
    #[test]
    fn an_undo_that_waits_stays_the_designs_when_something_is_picked_meanwhile() {
        // How often Undo is pressed before the pick and after it.
        for (before, after) in [(1, 0), (2, 0), (1, 1), (2, 1)] {
            let case = format!("{before} before the pick, {after} after it");
            let mut h = box_dialog_out();
            h.app.run("parameters.add", serde_json::json!({"name": "W", "expression": "40 mm"})).expect("a parameter");
            let made = h.app.run("solid.box", serde_json::json!({"corner": [100, 0, 0], "length": "W", "width": 5, "height": 5}));
            made.expect("a box as long as the parameter");
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.run_heavy("parameters.change", serde_json::json!({"name": "W", "expression": "50 mm"})).expect("it starts");
            let serial = h.app.deferred.as_ref().expect("worked out beside the window").serial;
            let undo = || crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND);
            let ctx = h.ctx.clone();
            h.app.dialog_window.keys_out.extend((0..before).map(|_| undo()));
            run_keys_of_held(&mut h.app, &ctx);
            let d = h.app.dialog.as_mut().expect("the dialog");
            crate::dialog_drag_undo::before_change(d);
            d.extra.insert("picked".into(), true.into());
            h.app.dialog_window.keys_out.extend((0..after).map(|_| undo()));
            for pass in 1..3 {
                run_keys_of_held(&mut h.app, &ctx);
                assert_eq!(h.app.dialog_window.keys_out.len(), before + after, "{case}: all wait in pass {pass}");
            }
            h.app.finish_heavy(serial);
            h.app.apply_off_thread = None;
            run_keys_of_held(&mut h.app, &ctx);
            assert!(h.app.dialog_window.keys_out.is_empty(), "{case}: they have run");
            let width = h.app.session.doc.params.iter().find(|p| p.name == "W").map(|p| p.expr.as_str());
            assert_eq!((width, h.app.session.doc.features.len()), (Some("40 mm"), 3 - before), "{case}: the change, and then the box");
            let d = h.app.dialog.as_ref().expect("the dialog stays open");
            assert_eq!(d.extra.contains_key("picked"), after == 0, "{case}: the dialog's own step");
        }
    }

    /// (#34244 review) Undo and Redo pressed in one input batch with a click on one of the form's options: the
    /// click comes first and forgets the drags, as it does in two frames, so the option stays clicked. Undo then
    /// takes back the design's last step, in the window as in the docked card, and a Redo of the drag goes
    /// nowhere. Fails when the drag's step is made after the click: the whole form went back to before the drag,
    /// and Thin Extrude was off again.
    #[test]
    fn an_option_clicked_together_with_an_undo_stays_clicked() {
        use crate::dialogs::Kind;
        for (own, redo) in [(true, false), (false, false), (true, true)] {
            let case = format!("own window: {own}, Redo: {redo}");
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.ctx.set_embed_viewports(false);
            h.os_windows.push(viewport());
            let sketch = h.app.run("sketch.create", serde_json::json!({"plane": "XY"})).expect("a sketch")["sketch"].as_u64().expect("its id");
            h.app.run("sketch.rectangle.two_point", serde_json::json!({"p0": [0, 0], "p1": [20, 10]})).expect("a rectangle");
            h.app.run("sketch.finish", serde_json::json!({})).expect("the sketch is finished");
            h.app.run("parameters.add", serde_json::json!({"name": "W", "expression": "40 mm"})).expect("the design's last step");
            let events = window_events();
            crate::dialogs::start_from_sketch(&mut h.app, "solid.extrude", sketch);
            h.frames(2);
            if own {
                h.app.start("ui.dialog_pop_out");
            }
            h.frames(3);
            let d = h.app.dialog.as_mut().expect("the Extrude dialog");
            assert_eq!(shows(&h.app.dialog_window, d), own, "{case}");
            crate::dialog_drag_undo::before_change(d);
            let Kind::Extrude { distance, .. } = &mut d.kind else { panic!("{case}: an Extrude") };
            *distance = "17 mm".into();
            if redo {
                assert!(crate::dialog_drag_undo::step(d, true), "{case}: the drag is taken back");
            }
            h.frames(1);
            let form = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().expect("still open").kind {
                Kind::Extrude { distance, thin, .. } => (distance.clone(), *thin),
                _ => panic!("still an Extrude"),
            };
            let (dragged, thin) = form(&h);
            assert!(!thin && (dragged == "17 mm") != redo, "{case}: {dragged}");
            let at = crate::scenario::rect_of("dialog:widget:Thin Extrude").expect("the option").center();
            let button =
                |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            let key = press(if redo { egui::Key::Y } else { egui::Key::Z }, egui::Modifiers::COMMAND);
            for batch in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false), key]] {
                if own {
                    events.replace(batch);
                    h.frames(1);
                } else {
                    h.frame_with(batch);
                }
            }
            h.frames(3);
            assert_eq!(form(&h), (dragged, true), "{case}: the option stays, and so does the distance");
            assert!(!crate::dialog_drag_undo::offers(&h.app, true) && !crate::dialog_drag_undo::offers(&h.app, false), "{case}: forgotten");
            assert_eq!(h.app.session.doc.params.iter().any(|p| p.name == "W"), redo, "{case}: the design's last step");
        }
    }

    /// (#34244 review) An Undo pressed in the dialog's window waits for a change that is worked out, and a
    /// modal card opens meanwhile, in the window of the dialog's design or in the main one. The key is dropped,
    /// as the main window drops its own: the change stays, under the card and once it closes. Fails when the
    /// key waits for the card too (undone when it closes), and when the main window's card is not seen (undone
    /// under it).
    #[test]
    fn a_modal_card_drops_the_undo_that_waits_for_a_change() {
        let view = egui::ViewportId::from_hash_of("a window of the dialog's design");
        egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
            let id = viewport.ids.this;
            let raw = egui::RawInput { viewport_id: id, viewports: std::iter::once((id, Default::default())).collect(), ..Default::default() };
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        for window in [view, egui::ViewportId::ROOT] {
            let mut h = box_dialog_out();
            h.app.run("parameters.add", serde_json::json!({"name": "W", "expression": "40 mm"})).expect("a parameter");
            let made = h.app.run("solid.box", serde_json::json!({"corner": [100, 0, 0], "length": "W", "width": 5, "height": 5}));
            made.expect("a box as long as the parameter");
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.run_heavy("parameters.change", serde_json::json!({"name": "W", "expression": "50 mm"})).expect("it starts");
            let serial = h.app.deferred.as_ref().expect("worked out beside the window").serial;
            h.app.dialog_window.keys_out.push(crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND));
            let ctx = host();
            let pass = |app: &mut SolveApp, open: bool| {
                let card = |ctx: &egui::Context| {
                    if open && ctx.viewport_id() == window {
                        let card = crate::ui_kit::Container::new(ctx, crate::ui_kit::Surface::Window);
                        card.modal(egui::Id::unique("a_card")).show(ctx, |ui| ui.label("Save changes?"));
                    }
                };
                let frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                    card(ui.ctx());
                    ui.ctx().show_viewport_immediate(view, egui::ViewportBuilder::default(), |ui, _| {
                        card(ui.ctx());
                        run_keys_of_held(app, ui.ctx());
                    });
                });
                { frame }.textures_delta.clear();
            };
            pass(&mut h.app, false);
            assert_eq!(h.app.dialog_window.keys_out.len(), 1, "the key waits for the change");
            pass(&mut h.app, true);
            h.app.finish_heavy(serial);
            h.app.apply_off_thread = None;
            for open in [true, true, false, false] {
                pass(&mut h.app, open);
                let width = h.app.session.doc.params.iter().find(|p| p.name == "W").map(|p| p.expr.as_str());
                assert_eq!((width, h.app.deferred.is_none()), (Some("50 mm"), true), "in the main window: {}, open: {open}", window != view);
            }
            assert!(h.app.dialog_window.keys_out.is_empty(), "the key is dropped");
        }
    }

    /// (#34244 review) The Edit menu offers Cut, Copy and Select All for the text of the dialog's window,
    /// which its items are sent to; without the system's focus the main window's own are offered. Fails
    /// when the menu reads the main window alone: with nothing selected in the design both were greyed,
    /// and the menu bar took the keys; and when Select All stays greyed for the field.
    #[test]
    fn the_edit_menu_reads_the_field_of_the_dialogs_window() {
        let ctx = host();
        let mut window = DialogWindow::default();
        let mut text = "12 mm".to_owned();
        let field = egui::Id::unique("a field of the window");
        let mut edit = |active: bool, window: &mut DialogWindow| {
            let info = egui::ViewportInfo { focused: Some(active), ..Default::default() };
            let draw = |ctx: &egui::Context| {
                egui::Area::new(egui::Id::unique("card")).show(ctx, |ui| ui.add(egui::TextEdit::singleline(&mut text).id(field)));
                ((), None)
            };
            in_window_with(&ctx, (&[], info), |_| {}, &Chords::default(), window, draw);
            window.edit
        };
        edit(true, &mut window);
        assert_eq!(edit(true, &mut window), Some(crate::edit_clipboard::EditMenu::default()), "no field, nothing to act on");
        focus_field(&mut window, field, 5);
        edit(true, &mut window);
        let menu = edit(true, &mut window).expect("the window has the keyboard");
        assert_eq!((menu.cut, menu.copy, menu.paste_text, menu.select_all), (true, true, true, true));
        assert_eq!(edit(false, &mut window), None, "the main window has it");

        let mut h = box_dialog_out();
        let offered = |h: &crate::scenario::Harness| crate::edit_clipboard::edit_menu(&h.app, &h.ctx);
        h.app.dialog_window.edit = None;
        assert!(!offered(&h).cut, "nothing is selected in the design");
        h.app.dialog_window.edit = Some(menu);
        assert_eq!(offered(&h), menu);
        // The main window has the keyboard again, and the dialog's has not been drawn since.
        let focused_in_main = |focused: bool| {
            let mut input = egui::RawInput::default();
            input.viewports.insert(viewport(), egui::ViewportInfo { focused: Some(focused), ..Default::default() });
            let mut seen = None;
            egui::Context::default().run_ui(input, |ui| seen = Some(crate::edit_clipboard::edit_menu(&h.app, ui.ctx()))).textures_delta.clear();
            seen.expect("drawn")
        };
        assert_eq!(focused_in_main(true), menu, "the window has the keyboard");
        assert!(!focused_in_main(false).cut, "the main window's own menu");
        let docked = h.app.dialog.as_ref().map(|d| d.opened).expect("the dialog");
        flip(&mut h.app.dialog_window, docked);
        assert!(!offered(&h).cut, "a docked card's fields are the main window's");
    }

    /// (#34244 review) The menu bar's Undo and Redo change the text of the field with the keyboard in the
    /// dialog's window, and the design stays as it is; with no field there they are the design's. Fails when they
    /// go by the main window's own fields alone: the design was undone, and the text stayed.
    #[test]
    fn the_edit_menus_undo_reaches_the_field_of_the_dialogs_window() {
        use crate::edit_clipboard::{MenuEdit, menu_edit};
        let mut h = box_dialog_out();
        h.app.run("solid.box", serde_json::json!({"length": 5, "width": 5, "height": 5})).expect("a box to undo");
        let depth = h.app.session.undo.len();
        let ctx = host();
        let field = egui::Id::unique("a field of the window");
        let mut text = "12 mm".to_owned();
        let mut frame = |h: &mut crate::scenario::Harness, events: &[egui::Event]| {
            let info = egui::ViewportInfo { focused: Some(true), ..Default::default() };
            let draw = |ctx: &egui::Context| {
                egui::Area::new(egui::Id::unique("card")).show(ctx, |ui| ui.add(egui::TextEdit::singleline(&mut text).id(field)));
                ((), None)
            };
            in_window_with(&ctx, (events, info), |_| {}, &Chords::default(), &mut h.app.dialog_window, draw);
            text.clone()
        };
        let choose = |h: &mut crate::scenario::Harness, edit| {
            let mut raw = egui::RawInput::default();
            raw.viewports.insert(viewport(), egui::ViewportInfo { focused: Some(true), ..Default::default() });
            menu_edit(&mut h.app, &host(), &mut raw, edit);
            assert!(raw.events.is_empty(), "nothing is pressed in the main window: {:?}", raw.events);
        };
        frame(&mut h, &[]);
        focus_field(&mut h.app.dialog_window, field, 5);
        for _ in 0..2 {
            frame(&mut h, &[]);
        }
        assert_eq!(frame(&mut h, &[egui::Event::Text("7".into())]), "7", "typed over the selected value");
        choose(&mut h, MenuEdit::Undo);
        assert_eq!(frame(&mut h, &[]), "12 mm", "the field's text is undone");
        assert_eq!(frame(&mut h, &[]), "12 mm", "once");
        choose(&mut h, MenuEdit::Redo);
        assert_eq!(frame(&mut h, &[]), "7");
        choose(&mut h, MenuEdit::SelectAll);
        assert_eq!(frame(&mut h, &[]), "7");
        assert_eq!(frame(&mut h, &[egui::Event::Text("8".into())]), "8", "typed over all of it");
        assert_eq!((h.app.session.undo.len(), h.app.dialog_window.keys_out.len()), (depth, 0), "the design is left alone");

        h.app.dialog_window.edit = Some(crate::edit_clipboard::EditMenu::default());
        choose(&mut h, MenuEdit::Undo);
        assert_eq!(h.app.session.undo.len(), depth - 1, "with no field, the design's Undo");
        assert!(h.app.dialog_window.menu_keys.is_empty());
    }

    /// (#34244 review) The dialog's window may be of a design shown in a window of its own: between that
    /// design's passes the app holds the main window's. The menu bar's Undo then still reaches the field of the
    /// dialog's window, and with no field there that dialog's design, never the main window's. Fails when the
    /// window's dialog is looked for in the design the app holds alone: the main window's design was undone.
    #[test]
    fn the_edit_menus_undo_reaches_the_dialog_of_a_design_shown_beside() {
        use crate::edit_clipboard::{MenuEdit, menu_edit, widget_has_keyboard};
        let mut h = box_dialog_out();
        let owner = h.app.docs.active_tab();
        let mut other = solidcraft_engine_app::session();
        other.execute("solid.box", &serde_json::json!({"length": 5, "width": 5, "height": 5})).expect("a box of the other design");
        let uid = other.uid;
        crate::documents::open_tab_behind(&mut h.app, other).expect("a second design");
        let main = crate::documents::tab_for_uid(&h.app, uid).expect("its tab");
        let ctx = host();
        let field = egui::Id::unique("a field of the window");
        let mut text = "12 mm".to_owned();
        let mut frame = |h: &mut crate::scenario::Harness, events: &[egui::Event]| {
            let info = egui::ViewportInfo { focused: Some(true), ..Default::default() };
            let draw = |ctx: &egui::Context| {
                egui::Area::new(egui::Id::unique("card")).show(ctx, |ui| ui.add(egui::TextEdit::singleline(&mut text).id(field)));
                ((), None)
            };
            in_window_with(&ctx, (events, info), |_| {}, &Chords::default(), &mut h.app.dialog_window, draw);
            text.clone()
        };
        // What the menu bar offers and does between the passes, while the dialog's window has the keyboard.
        let choose = |h: &mut crate::scenario::Harness, edit| {
            let mut raw = egui::RawInput::default();
            raw.viewports.insert(viewport(), egui::ViewportInfo { focused: Some(true), ..Default::default() });
            let asked = host();
            asked.run_ui(raw.clone(), |ui| assert!(widget_has_keyboard(&h.app, ui.ctx()), "{edit:?} is offered")).textures_delta.clear();
            menu_edit(&mut h.app, &asked, &mut raw, edit);
            assert!(raw.events.is_empty(), "nothing is pressed in the main window: {:?}", raw.events);
        };
        frame(&mut h, &[]);
        focus_field(&mut h.app.dialog_window, field, 5);
        for _ in 0..2 {
            frame(&mut h, &[]);
        }
        assert_eq!(frame(&mut h, &[egui::Event::Text("7".into())]), "7", "typed over the selected value");
        let steps = |h: &crate::scenario::Harness| (h.app.session.undo.len(), h.app.session.doc.features.len());
        for (edit, after) in [(MenuEdit::Undo, "12 mm"), (MenuEdit::Redo, "7")] {
            assert!(crate::documents::select_tab(&mut h.app, main), "the main window's design");
            assert!(h.app.dialog.is_none(), "the dialog waits with its own design");
            choose(&mut h, edit);
            assert_eq!(steps(&h), (1, 1), "the main window's design is left alone");
            assert!(crate::documents::select_tab(&mut h.app, owner));
            assert_eq!(frame(&mut h, &[]), after, "{edit:?} in the field");
            assert_eq!(steps(&h), (1, 1), "and so is the dialog's");
        }

        // No field has the keyboard: the dialog's design takes it, in its own pass.
        h.app.dialog_window.edit = Some(crate::edit_clipboard::EditMenu::default());
        assert!(crate::documents::select_tab(&mut h.app, main));
        choose(&mut h, MenuEdit::Undo);
        choose(&mut h, MenuEdit::SelectAll);
        assert_eq!((steps(&h), h.app.session.selection.len()), ((1, 1), 0), "the main window's design is left alone");
        assert!(crate::documents::select_tab(&mut h.app, owner));
        frame(&mut h, &[]);
        run_keys_of_held(&mut h.app, &ctx);
        assert_eq!(steps(&h), (0, 0), "the box of the dialog's design is undone");

        // A dialog that has closed since is nobody's.
        h.app.dialog_window.edit = Some(crate::edit_clipboard::EditMenu { paste_text: true, ..Default::default() });
        h.app.dialog = None;
        assert!(crate::documents::select_tab(&mut h.app, main));
        assert!(!field_has_keyboard(&h.app) && !of_design_beside(&h.app));
    }

    /// (#34244 review) An Escape between the two keys of a shortcut, all in one input batch, ends the wait
    /// in its place: the second key completes nothing and the dialog stays. A second Escape is the
    /// dialog's. Fails when the Escape is taken after the keys: the shortcut ran Dialog OK.
    #[test]
    fn an_escape_between_two_keys_ends_their_wait_in_its_place() {
        use egui::{Key, Modifiers};
        let (first, second) = (press(Key::K, Modifiers::COMMAND), press(Key::J, Modifiers::COMMAND));
        let escape = press(Key::Escape, Modifiers::NONE);
        let after = |events: &[egui::Event]| {
            let mut h = box_dialog_out();
            crate::keymap::bind(&mut h.app, "ui.dialog_ok", "Ctrl+K Ctrl+J", true).expect("free keys");
            let next = window_events();
            h.frames(2);
            next.borrow_mut().extend_from_slice(events);
            h.frames(3);
            let asked = h.app.applying.is_some() || h.app.dialog.as_ref().is_some_and(|d| d.confirm);
            (h.app.dialog.is_some(), asked, crate::keymap::waiting_first(&h.app).is_some(), h.app.session.doc.features.len())
        };
        assert_eq!(after(&[first.clone(), escape.clone(), second.clone()]), (true, false, false, 1), "the dialog stays, unanswered");
        assert_eq!(after(&[first, escape.clone(), second, escape]), (false, false, false, 1), "the last Escape closes it");
    }

    /// (#34244 review) A key of a dialog whose design is shown in a window of its own waits for that
    /// design's change: the main window's pass, which holds another design, leaves it for the pass of
    /// its own design. A menu or another input owner of the main window still drops it. Fails when
    /// the main window's pass takes the queue: the Undo was dropped.
    #[test]
    fn the_main_windows_pass_leaves_the_keys_of_a_design_shown_beside() {
        let mut h = box_dialog_out();
        let owner = h.app.docs.active_tab();
        let other = solidcraft_engine_app::session();
        let uid = other.uid;
        crate::documents::open_tab_behind(&mut h.app, other).expect("a second design");
        let main = crate::documents::tab_for_uid(&h.app, uid).expect("its tab");
        let queue = [crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND)];
        let ctx = h.ctx.clone();
        for owned in [false, true] {
            h.app.dialog_window.keys_out = queue.to_vec();
            assert!(crate::documents::select_tab(&mut h.app, main), "the main window's design");
            assert!(of_design_beside(&h.app));
            if owned {
                drop_keys(&mut h.app);
            } else {
                crate::toolbar::shortcuts(&mut h.app, &ctx);
            }
            assert_eq!(h.app.dialog_window.keys_out.as_slice(), if owned { &[] } else { &queue[..] }, "an input owner: {owned}");
            assert!(crate::documents::select_tab(&mut h.app, owner), "the dialog's design");
            run_keys_of_held(&mut h.app, &ctx);
            assert_eq!(h.app.session.doc.features.len(), usize::from(owned), "the box is undone in its own design, or the key dropped");
            h.app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 20})).expect("a box again");
        }
    }

    /// The events of the next frame of the dialog's window, which the app's frames then draw as the runner
    /// does: a viewport of its own that has the system's keyboard, no field of it focused.
    fn window_events() -> std::rc::Rc<std::cell::RefCell<Vec<egui::Event>>> {
        window_events_in(false)
    }

    /// [`window_events`], with the keyboard left to the field that has it (`field`).
    fn window_events_in(field: bool) -> std::rc::Rc<std::cell::RefCell<Vec<egui::Event>>> {
        window_events_and_close(field).0
    }

    /// [`window_events_in`], and whether the system's close button is pressed in the window's next pass.
    #[allow(clippy::type_complexity)]
    fn window_events_and_close(field: bool) -> (std::rc::Rc<std::cell::RefCell<Vec<egui::Event>>>, std::rc::Rc<std::cell::Cell<bool>>) {
        let next = std::rc::Rc::<std::cell::RefCell<Vec<egui::Event>>>::default();
        let events = std::rc::Rc::clone(&next);
        let close = std::rc::Rc::<std::cell::Cell<bool>>::default();
        let closing = std::rc::Rc::clone(&close);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let closes = closing.take().then_some(egui::ViewportEvent::Close);
            let info = egui::ViewportInfo {
                focused: Some(true),
                native_pixels_per_point: Some(1.0),
                events: closes.into_iter().collect(),
                ..Default::default()
            };
            let raw = egui::RawInput {
                viewport_id: id,
                viewports: std::iter::once((id, info)).collect(),
                time: Some(ctx.input(|i| i.time)),
                events: std::mem::take(&mut *events.borrow_mut()),
                ..Default::default()
            };
            let pass = |ui: &mut egui::Ui| {
                if let Some(focused) = ui.ctx().memory(|m| m.focused()).filter(|_| !field) {
                    ui.ctx().memory_mut(|m| m.surrender_focus(focused));
                }
                (viewport.viewport_ui_cb)(ui);
            };
            ctx.run_ui(raw, pass).textures_delta.clear();
        });
        (next, close)
    }

    /// (#34244 review) Dialog OK's key and Escape in one batch, in a Move with two places collected: as in a
    /// docked dialog the Escape empties them first and the dialog stays open, with nothing moved, and the next
    /// Escape closes it. Fails when the Escape goes with the key (the two copies were made), and when OK still
    /// runs beside the Escape.
    #[test]
    fn an_escape_beside_the_ok_key_empties_the_places_first() {
        let mut h = box_dialog_out();
        crate::dialogs::cancel(&mut h.app);
        let next = window_events();
        h.app.start("solid.move");
        h.frames(2);
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        let d = h.app.dialog.as_mut().expect("the Move dialog");
        assert!(shows(&h.app.dialog_window, d), "in its own window");
        let point = |x: f64, y: f64| solidcraft_engine::Sel::Face { body: "Body1".into(), index: 0, point: cad_values::Vec3::new(x, y, 0.0) };
        d.kind = crate::dialogs_move::kind(crate::dialogs_move::POINT_TO_POINT, &h.app.session.doc);
        d.inputs = crate::dialogs_move::inputs(crate::dialogs_move::POINT_TO_POINT);
        d.inputs[0].items = vec![solidcraft_engine::Sel::Body { name: "Body1".into() }];
        d.inputs[1].items = vec![solidcraft_engine::Sel::Vertex { body: String::new(), point: cad_values::Vec3::ZERO }];
        d.inputs[2].items = vec![point(30.0, 0.0), point(0.0, 40.0)];
        next.borrow_mut().extend([press(egui::Key::F9, egui::Modifiers::NONE), press(egui::Key::Escape, egui::Modifiers::NONE)]);
        h.frames(4);
        assert!(next.borrow().is_empty(), "the window read both keys");
        let d = h.app.dialog.as_ref().expect("the dialog stays open");
        assert_eq!(d.inputs.iter().map(|input| input.items.len()).collect::<Vec<_>>(), [1, 1, 0], "only the places are emptied");
        assert!(d.error.is_none(), "{:?}", d.error);
        h.settle();
        assert_eq!(h.app.session.model.state().bodies.len(), 1, "nothing was applied");
        next.borrow_mut().push(press(egui::Key::Escape, egui::Modifiers::NONE));
        h.frames(3);
        assert!(h.app.dialog.is_none(), "the next Escape closes it");
        assert_eq!(h.app.session.model.state().bodies.len(), 1);
    }

    /// (#34244 review) A shortcut of two keys, one after the other (#12190), pressed in the dialog's window:
    /// the first key waits, and the second runs the command, in one batch or in two. What ends the wait in the
    /// main window ends it here: Escape does nothing else, another key does what it does alone, and time.
    /// Fails when each key is looked up alone: nothing ran.
    #[test]
    fn two_keys_pressed_in_the_window_run_their_command() {
        use egui::{Key, Modifiers};
        let waiting = |h: &crate::scenario::Harness| crate::keymap::waiting_first(&h.app).map(str::to_owned);
        let (first, second) = (press(Key::K, Modifiers::COMMAND), press(Key::J, Modifiers::COMMAND));
        let out = |keys: &str| {
            let mut h = box_dialog_out();
            crate::keymap::bind(&mut h.app, "ui.dialog_ok", keys, true).expect("free keys");
            let next = window_events();
            h.frames(2);
            (h, next)
        };
        let send = |h: &mut crate::scenario::Harness, next: &std::cell::RefCell<Vec<egui::Event>>, events: &[egui::Event]| {
            // The keys of the batch before are let go first: egui takes a key still down for a repeat.
            let up = |key| egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
            next.borrow_mut().extend([Key::K, Key::J, Key::Z, Key::Enter, Key::Escape].map(up));
            next.borrow_mut().extend_from_slice(events);
            h.frames(3);
        };
        let answered = |h: &mut crate::scenario::Harness, how: &str| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while h.app.dialog.is_some() {
                let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
                assert!(refused.is_none() && std::time::Instant::now() < deadline, "{how}: Dialog OK did not run: {refused:?}");
                h.frames(1);
            }
            assert_eq!((h.app.session.doc.features.len(), waiting(h)), (2, None), "{how}: the dialog's box is made");
        };
        let held = egui::Event::Key { key: Key::ControlLeft, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };

        let (mut h, next) = out("Ctrl+K Ctrl+J");
        send(&mut h, &next, std::slice::from_ref(&second));
        assert_eq!(waiting(&h), None, "the second key alone begins nothing");
        // The first key held down is one press, and Escape only ends its wait.
        send(&mut h, &next, &[first.clone(), first.clone()]);
        next.borrow_mut().extend([first.clone(), held.clone()]);
        h.frames(3);
        assert_eq!(waiting(&h).as_deref(), Some("Ctrl+K"));
        send(&mut h, &next, &[press(Key::Escape, Modifiers::NONE)]);
        assert_eq!((waiting(&h), h.app.dialog.is_some()), (None, true), "Escape ends the wait alone");
        send(&mut h, &next, &[first.clone(), press(Key::Escape, Modifiers::NONE)]);
        assert_eq!((waiting(&h), h.app.dialog.is_some()), (None, true), "also in one batch with the first key");
        // So does time.
        send(&mut h, &next, std::slice::from_ref(&first));
        h.frames(310);
        assert_eq!(waiting(&h), None);
        send(&mut h, &next, std::slice::from_ref(&second));
        assert!(h.app.dialog.as_ref().is_some_and(|d| !d.confirm), "the second key long after the first does nothing");
        send(&mut h, &next, std::slice::from_ref(&first));
        send(&mut h, &next, &[held, second.clone()]);
        answered(&mut h, "one after the other");

        let (mut h, next) = out("Ctrl+K Ctrl+J");
        send(&mut h, &next, &[first.clone(), second.clone()]);
        answered(&mut h, "in one batch");

        // Enter completes a shortcut, and answers the dialog where it completes none.
        for keys in ["Ctrl+K Enter", "Ctrl+K Ctrl+J"] {
            let (mut h, next) = out(keys);
            send(&mut h, &next, std::slice::from_ref(&first));
            assert_eq!(waiting(&h).as_deref(), Some("Ctrl+K"), "{keys}");
            send(&mut h, &next, &[press(Key::Enter, Modifiers::NONE)]);
            answered(&mut h, keys);
        }

        // A key that completes none does its own work: the design's Undo.
        let (mut h, next) = out("Ctrl+K Ctrl+J");
        send(&mut h, &next, std::slice::from_ref(&first));
        send(&mut h, &next, &[press(Key::Z, Modifiers::COMMAND), second]);
        assert_eq!((h.app.session.doc.features.len(), waiting(&h)), (0, None), "the box is undone");
        assert!(h.app.dialog.as_ref().is_some_and(|d| !d.confirm), "and the second key after it does nothing");

        // Without such a shortcut no key waits.
        let (mut h, next) = out("F9");
        send(&mut h, &next, std::slice::from_ref(&first));
        assert_eq!(waiting(&h), None);
    }

    /// (#34244 review) A field of the dialog's window asks for the names it completes from as one of the
    /// main window does. Fails when the request is counted in the frames of the window it comes from:
    /// a window opened later has drawn fewer, and the main window took the request for an old one.
    #[test]
    fn a_field_of_the_dialogs_window_gets_its_completions() {
        let ctx = host();
        for _ in 0..3 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
        let asked = std::cell::Cell::new(None);
        let draw = |ctx: &egui::Context| {
            assert_ne!(ctx.cumulative_frame_nr(), ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT));
            crate::params_dialog::request_completions(ctx);
            asked.set(Some(crate::params_dialog::completions_requested(ctx)));
            ((), None)
        };
        in_window(&ctx, &[], &Chords::default(), &mut DialogWindow::default(), draw);
        assert_eq!(asked.get(), Some(true));
        ctx.run_ui(egui::RawInput::default(), |ui| asked.set(Some(crate::params_dialog::completions_requested(ui.ctx())))).textures_delta.clear();
        assert_eq!(asked.get(), Some(false), "for that frame alone");
    }

    /// (#34244 review) Dialog OK's key and Shift+Enter in one batch: the key only asks for OK, and the
    /// Enter reaches the dialog with it, its Shift included, as in a docked card. Fails when the key
    /// takes the Enter along: an extrusion kept its operation instead of making a new body.
    #[test]
    fn an_enter_beside_the_ok_key_keeps_its_shift() {
        let mut h = box_dialog_out();
        h.app.dialog_window.keys_out.push("F9".into());
        h.app.dialog_window.enter_later = Some(true);
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.confirm), "OK is asked for");
        assert_eq!(h.app.dialog_window.enter_later, Some(true));
    }

    /// (#34244 review) An Enter, or a click on OK, that waits for its dialog's design is left
    /// alone by a pass that holds another design and has no key to run: the design may be shown in
    /// a window of its own, whose pass gives it to the dialog. With keys to run they are dropped
    /// together, and nothing is left for the dialog open next. Fails when the pass clears them
    /// first: the Enter was lost and had to be pressed again.
    #[test]
    fn an_enter_that_waits_is_left_alone_by_another_designs_pass() {
        let mut h = box_dialog_out();
        let ctx = h.ctx.clone();
        let waits = |h: &crate::scenario::Harness| (h.app.dialog_window.enter_later, h.app.dialog_window.answer_later);
        h.app.dialog_window.enter_later = Some(true);
        h.app.dialog_window.answer_later = Some(crate::ui_kit::Action::Ok);
        // The dialog is away with its own design, and this pass holds one without a dialog.
        let away = h.app.dialog.take();
        run_keys(&mut h.app, &ctx);
        assert_eq!(waits(&h), (Some(true), Some(crate::ui_kit::Action::Ok)));
        h.app.dialog_window.keys_out.push("F9".into());
        run_keys(&mut h.app, &ctx);
        assert_eq!(waits(&h), (None, None), "dropped with the key pressed before them");
        h.app.dialog = away;
    }

    /// (#34244 review) Dialog OK, Ctrl+Z and then Ctrl+S in one batch: OK is only asked for, so the
    /// main window's shortcuts would go on to the design's Undo and to Save for a docked card, and
    /// they do here. Fails when the queue stops at OK (nothing was saved, and nothing said so), and
    /// when only Save runs after it (the box that was to be undone was saved).
    #[test]
    fn save_runs_after_a_dialog_ok_of_the_same_batch() {
        let mut h = box_dialog_out();
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-dialog-window-ok-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        h.app.run("file.save_as", serde_json::json!({"path": dir.join("plate.sc")})).expect("saved once");
        h.app.run("solid.box", serde_json::json!({"length": 5, "width": 5, "height": 5})).expect("a second box");
        let undo_depth = h.app.session.undo.len();
        let key = |key| crate::keymap::key_name(key, egui::Modifiers::COMMAND);
        h.app.dialog_window.keys_out.extend(["F9".to_owned(), key(egui::Key::Z), key(egui::Key::S)]);
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.confirm), "OK is asked for");
        assert_eq!((h.app.session.undo.len(), h.app.session.doc.features.len()), (undo_depth - 1, 1), "the Undo after it is the design's");
        assert!(h.app.saving.is_some() || !h.app.session.is_dirty(), "and the design is being saved");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        // OK met the running save: it is refused as a docked card's is, the dialog says why, and OK
        // pressed once the file is written applies it.
        let mut refused = None;
        while h.app.saving.is_some() || h.app.dialog.is_some() {
            refused = refused.or_else(|| h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            assert!(std::time::Instant::now() < deadline, "the save or OK did not finish: {refused:?}");
            if h.app.saving.is_none()
                && let Some(why) = refused.take()
            {
                assert!(why.contains("a file operation is in progress"), "{why}");
                crate::dialogs::confirm(&mut h.app);
            }
            h.frames(1);
        }
        std::fs::remove_dir_all(dir).expect("the folder goes");
    }

    /// (#34244 review) Ctrl+Z and a click on OK in one input batch of the dialog's window: the Undo
    /// runs first, as it does for a docked card, and OK then meets the design it leaves. The
    /// design's one box is undone and the dialog makes its own, so one box is left. Fails when the
    /// click is taken at once: the dialog applied beside the box still to be undone, and the Undo
    /// was dropped with the closed dialog, which left two.
    #[test]
    fn a_click_on_ok_waits_for_the_undo_pressed_with_it() {
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let events = std::rc::Rc::clone(&sent);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let info = egui::ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(true), ..Default::default() };
            let raw = egui::RawInput {
                viewport_id: id,
                viewports: std::iter::once((id, info)).collect(),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 900.0))),
                events: events.take(),
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        let mut h = box_dialog_out();
        h.frames(3);
        let boxes = |h: &crate::scenario::Harness| h.app.session.doc.features.len();
        assert_eq!(boxes(&h), 1);
        let ok = solidcraft_ui_registry::rect_of("dialog:ok").expect("the card's OK").center();
        let button =
            |pressed| egui::Event::PointerButton { pos: ok, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        sent.replace(vec![egui::Event::PointerMoved(ok)]);
        h.frames(1);
        sent.replace(vec![button(true)]);
        h.frames(1);
        sent.replace(vec![button(false), press(egui::Key::Z, egui::Modifiers::COMMAND)]);
        h.frames(1);
        assert_eq!(h.app.dialog_window.answer_later, Some(crate::ui_kit::Action::Ok), "the click waits for the Undo");
        assert_eq!(boxes(&h), 1, "nothing is made yet");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
            assert!(refused.is_none() && std::time::Instant::now() < deadline, "OK did not finish: {refused:?}");
            h.frames(1);
        }
        assert_eq!(boxes(&h), 1, "the first box is undone and the dialog's made");
    }

    /// (#34244 review) OK or Cancel clicked in the corner of the view, and an Enter that a field of the
    /// dialog's window takes, wait for an Undo pressed there before them, as OK on the card does. The
    /// design's one box is undone in each case, and OK and the Enter then make the dialog's. Fails when
    /// one of them is taken at once: the Undo was dropped with the closed dialog, and the first box stayed.
    #[test]
    fn the_corner_and_a_fields_enter_wait_for_the_undo_pressed_before_them() {
        use crate::ui_kit::Action;
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let events = std::rc::Rc::clone(&sent);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let info = egui::ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(true), ..Default::default() };
            let raw = egui::RawInput {
                viewport_id: id,
                viewports: std::iter::once((id, info)).collect(),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 900.0))),
                events: events.take(),
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        let boxes = |h: &crate::scenario::Harness| h.app.session.doc.features.len();
        for (corner, left) in [(Some(Action::Ok), 1), (Some(Action::Cancel), 0), (None, 1)] {
            let mut h = box_dialog_out();
            h.frames(3);
            assert_eq!(boxes(&h), 1);
            if corner.is_none() {
                let fields = solidcraft_ui_registry::rects("dialog:widget:");
                let length = fields.iter().find(|(name, _)| name.to_lowercase().ends_with("length"));
                let field = length.unwrap_or_else(|| panic!("no Length field: {fields:?}")).1.center();
                let button = |pressed| egui::Event::PointerButton {
                    pos: field,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                for event in [egui::Event::PointerMoved(field), button(true), button(false)] {
                    sent.replace(vec![event]);
                    h.frames(1);
                }
                assert!(h.app.dialog.as_ref().is_some_and(|d| d.value_focus().is_some()), "the field has the keyboard");
                sent.replace(vec![press(egui::Key::Enter, egui::Modifiers::NONE)]);
            }
            // The dialog's pass alone: the app's shortcuts, which run the Undo, come in the next frame.
            h.app.dialog_window.keys_out.push(crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND));
            h.app.viewport.corner = corner;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
            let mut input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            for (id, info) in &mut input.viewports {
                info.focused = Some(*id != egui::ViewportId::ROOT);
            }
            input.viewports.entry(viewport()).or_default().native_pixels_per_point = Some(1.0);
            let ctx = h.ctx.clone();
            ctx.run_ui(input, |ui| crate::dialogs::show(&mut h.app, ui.ctx())).textures_delta.clear();
            assert!(sent.borrow().is_empty(), "the window has read its input");
            assert!(h.app.dialog.is_some() && h.app.applying.is_none(), "{corner:?} waits for the Undo");
            // The card's footer reads the field's Enter as OK too, as a docked card's does.
            let waits = (h.app.dialog_window.answer_later, h.app.dialog_window.enter_later);
            assert_eq!(waits, (corner.or(Some(Action::Ok)), corner.is_none().then_some(false)));
            assert_eq!(boxes(&h), 1, "nothing is made yet");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while h.app.dialog.is_some() {
                let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
                assert!(refused.is_none() && std::time::Instant::now() < deadline, "{corner:?} did not finish: {refused:?}");
                h.frames(1);
            }
            assert_eq!(boxes(&h), left, "{corner:?}: the first box is undone");
        }
    }

    /// (#34244 review) A press in the dialog's window ends a text selection of the main window (the
    /// Assistant's transcript), and the word a double-click selects on a label of the card itself
    /// stays selected. egui forgets the selections of all windows at once, so it fails both when
    /// the window ends none and when it does so after the card is drawn.
    #[test]
    fn a_press_in_the_window_ends_a_selection_elsewhere_and_keeps_its_own() {
        let ctx = host();
        let selected = || ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
        let label = |ctx: &egui::Context, text: &str| {
            let area = egui::Area::new(egui::Id::unique(text)).fixed_pos(egui::pos2(20.0, 20.0));
            area.show(ctx, |ui| ui.label(text)).response.rect.left_center() + egui::vec2(6.0, 0.0)
        };
        let button =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let main = |events: Vec<egui::Event>| {
            let mut at = egui::Pos2::ZERO;
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| at = label(ui.ctx(), "transcript")).textures_delta.clear();
            at
        };
        main(Vec::new());
        let at = main(Vec::new());
        main(vec![egui::Event::PointerMoved(at)]);
        main(vec![button(at, true)]);
        main(vec![button(at, false)]);
        main(vec![button(at, true)]);
        main(vec![button(at, false)]);
        assert!(selected(), "a word of the transcript");
        let mut window = DialogWindow::default();
        let mut card = |events: &[egui::Event]| {
            let transcript = |ctx: &egui::Context| {
                label(ctx, "transcript");
            };
            let draw = |ctx: &egui::Context| (label(ctx, "card"), None);
            in_window_with(&ctx, (events, egui::ViewportInfo::default()), transcript, &Chords::default(), &mut window, draw).0
        };
        card(&[]);
        let at = card(&[]);
        assert!(selected(), "a pass of the window alone ends nothing");
        let away = at + egui::vec2(0.0, 200.0);
        card(&[egui::Event::PointerMoved(away)]);
        card(&[button(away, true)]);
        assert!(!selected(), "a press in the window does");
        card(&[button(away, false)]);
        card(&[egui::Event::PointerMoved(at)]);
        card(&[button(at, true)]);
        card(&[button(at, false)]);
        card(&[button(at, true)]);
        assert!(selected(), "the word under the double-click, on the frame of its press");
        card(&[button(at, false)]);
        assert!(selected(), "and after it");
    }

    /// (#34244 review) Ctrl+S pressed in the dialog's window saves the design, as with the docked
    /// card, and the dialog stays open where it is.
    #[test]
    fn save_runs_from_the_dialogs_window() {
        let mut h = box_dialog_out();
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-dialog-window-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("plate.sc");
        h.app.run("file.save_as", serde_json::json!({"path": path})).expect("saved once");
        h.app.run("solid.box", serde_json::json!({"length": 5, "width": 5, "height": 5})).expect("a second box");
        assert!(h.app.session.is_dirty(), "changed since");
        h.app.dialog_window.keys_out.push(crate::keymap::key_name(egui::Key::S, egui::Modifiers::COMMAND));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.session.is_dirty() {
            assert!(std::time::Instant::now() < deadline, "nothing was saved: {:?}", h.app.status);
            h.frames(1);
        }
        assert!(h.app.dialog.as_ref().is_some_and(|d| shows(&h.app.dialog_window, d)), "the dialog is left alone");
        std::fs::remove_dir_all(dir).expect("the folder goes");
    }

    /// (#34244 review) Ctrl+S and Ctrl+Shift+S with the keyboard in a value field of the dialog's window do what
    /// they do in the docked card's (#42084): a value that can't be read is said so and nothing is saved, any
    /// other stays in the open dialog while the design is saved, and the field keeps the keyboard. Fails when the
    /// window leaves the keys to its field (nothing was saved, and nothing said so), and when the field gets the
    /// keyboard back only after the window has read its keys (the next one ran Undo).
    #[test]
    fn save_in_a_field_of_the_window_takes_the_typed_value_first() {
        use egui::{Key, Modifiers};
        let mut h = box_dialog_out();
        crate::keymap::bind(&mut h.app, "edit.undo", "F8", false).expect("F8 is free");
        let next = window_events_in(true);
        let path = h.dir.join("plate.sc");
        h.app.run("file.save_as", serde_json::json!({"path": path})).expect("saved once");
        h.frames(2);
        let at = crate::scenario::rect_of("dialog:widget:ui.length").expect("the Length field").center();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        // A key is let go in the frame it is pressed in: held, its next press would be a repeat.
        let send = |h: &mut crate::scenario::Harness, event: egui::Event| {
            let mut released = event.clone();
            next.borrow_mut().push(event);
            if let egui::Event::Key { pressed, .. } = &mut released {
                *pressed = false;
                next.borrow_mut().push(released);
            }
            h.frames(1);
        };
        for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
            send(&mut h, event);
        }
        for (typed, shift, saved) in [("12 +", false, false), ("12 +", true, false), ("12 mm", false, true), ("13 mm", true, true)] {
            h.app.session.doc_mut().name.push('2');
            let copy = h.dir.join(format!("{}.sc", h.app.session.doc.name));
            h.app.status = None;
            assert!(h.app.session.is_dirty(), "{typed}: changed since");
            send(&mut h, press(Key::A, Modifiers::COMMAND));
            send(&mut h, egui::Event::Text(typed.into()));
            assert!(field_has_keyboard(&h.app), "{typed}: typed in the field");
            send(&mut h, press(Key::S, Modifiers { shift, ..Modifiers::COMMAND }));
            h.frames(1);
            // The field was without the keyboard for that frame alone: the next key runs no command.
            send(&mut h, press(Key::F8, Modifiers::NONE));
            h.frames(6);
            h.settle();
            assert_eq!(h.app.session.doc.features.len(), 1, "{typed}: Undo's key was pressed in the field");
            assert_eq!(h.app.session.is_dirty(), !saved, "{typed}, Shift {shift}: {:?}", h.app.status);
            let refused = h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.starts_with("The design was not saved"));
            assert_eq!(refused, !saved, "{typed}, Shift {shift}: {:?}", h.app.status);
            assert!(h.app.dialog.as_ref().is_some_and(|d| shows(&h.app.dialog_window, d)), "the dialog stays in its window");
            assert!(field_has_keyboard(&h.app) && h.app.save_typed.is_none(), "{typed}: typing goes on in the field");
            assert_eq!(copy.exists(), saved && shift, "{typed}: Save As asks for a file of its own");
        }
        // The value is the dialog's still: OK makes the box with it.
        h.app.start("ui.dialog_ok");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            assert!(std::time::Instant::now() < deadline, "the dialog did not close: {:?}", h.app.status);
            h.frames(1);
        }
        let boxes: Vec<_> = h.app.session.doc.features.iter().map(|f| format!("{:?}", f.kind)).collect();
        assert!(boxes.len() == 2 && boxes[1].contains("13"), "{boxes:?}");
    }

    /// (#34244 review) The window is closed by the system's button, or docked by the command, while a save takes
    /// the value typed in one of its fields: in the pass of Ctrl+S itself, or in the next one. The value is read
    /// first, and then the dialog docks: one that can't be read refuses the save, as in the docked card. Fails
    /// when the window goes at once: the main window found no value to read, and the design was saved.
    #[test]
    fn closing_the_window_waits_for_the_value_a_save_takes() {
        use egui::{Key, Modifiers};
        for (typed, passes, command) in [("12 +", 0, false), ("12 +", 1, false), ("12 +", 1, true), ("12 mm", 0, false), ("12 mm", 1, false)] {
            let case = format!("{typed}, closed {passes} passes after the key, by the command: {command}");
            let mut h = box_dialog_out();
            let (events, close) = window_events_and_close(true);
            let path = h.dir.join("plate.sc");
            h.app.run("file.save_as", serde_json::json!({"path": path})).expect("saved once");
            h.frames(2);
            let at = crate::scenario::rect_of("dialog:widget:ui.length").expect("the Length field").center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let keys = [press(Key::A, Modifiers::COMMAND), egui::Event::Text(typed.into())];
            for event in [egui::Event::PointerMoved(at), button(true), button(false)].into_iter().chain(keys) {
                events.replace(vec![event]);
                h.frames(1);
            }
            h.app.session.doc_mut().name.push('2');
            h.app.status = None;
            assert!(h.app.session.is_dirty() && field_has_keyboard(&h.app), "{case}: typed, and changed since");
            events.replace(vec![press(Key::S, Modifiers::COMMAND)]);
            for pass in 0..=passes {
                close.set(!command && pass == passes);
                h.frames(1);
            }
            if command {
                h.app.start("ui.dialog_pop_out");
            }
            h.frames(6);
            h.settle();
            assert_eq!((h.app.dialog_window.popped, h.app.save_typed.is_none()), (None, true), "{case}: docked, and the save is through");
            assert!(h.app.dialog.is_some(), "{case}: the command goes on");
            let refused = h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.starts_with("The design was not saved"));
            let bad = typed == "12 +";
            assert_eq!((refused, h.app.session.is_dirty()), (bad, bad), "{case}: {:?}", h.app.status);
        }
    }

    /// A function key or a Ctrl chord bound to Dialog OK, pressed in a value field of the dialog's window,
    /// makes the feature with the value typed there, as in the docked card (#24180); a letter bound to it is
    /// typing. Fails when the window passes on no key but Enter from a field: nothing happened.
    #[test]
    fn dialog_oks_own_key_runs_from_a_value_field_of_the_window() {
        use egui::{Key, Modifiers};
        for (name, event, runs) in [
            ("F9", press(Key::F9, Modifiers::NONE), true),
            ("Ctrl+Shift+M", press(Key::M, Modifiers { shift: true, ..Modifiers::COMMAND }), true),
            ("M", press(Key::M, Modifiers::NONE), false),
        ] {
            let mut h = box_dialog_out();
            crate::keymap::bind(&mut h.app, "ui.dialog_ok", name, true).expect(name);
            let events = window_events_in(true);
            h.frames(2);
            let at = crate::scenario::rect_of("dialog:widget:ui.length").expect("the Length field").center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let keys = [press(Key::A, Modifiers::COMMAND), egui::Event::Text("13 mm".into())];
            for event in [egui::Event::PointerMoved(at), button(true), button(false)].into_iter().chain(keys) {
                events.replace(vec![event]);
                h.frames(1);
            }
            assert!(field_has_keyboard(&h.app), "{name}: typed in the field");
            events.replace(vec![event]);
            h.frames(2);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while runs && h.app.dialog.is_some() {
                assert!(std::time::Instant::now() < deadline, "{name}: the dialog did not close: {:?}", h.app.status);
                h.frames(1);
            }
            let boxes: Vec<_> = h.app.session.doc.features.iter().map(|f| format!("{:?}", f.kind)).collect();
            assert_eq!(boxes.len(), if runs { 2 } else { 1 }, "{name}: {boxes:?}");
            assert!(!runs || boxes[1].contains("13"), "{name}: {boxes:?}");
        }
    }

    /// (#34244 review) Save All pressed in the dialog's window saves every open design that has a file, as with the docked
    /// card. Its key is read from the window and held it is taken once; before, it was passed over.
    #[test]
    fn save_all_runs_from_the_dialogs_window() {
        let keys = egui::Modifiers { alt: true, ..egui::Modifiers::COMMAND };
        let mut window = DialogWindow::default();
        let held = egui::Event::Key { key: egui::Key::S, physical_key: None, pressed: true, repeat: true, modifiers: keys };
        in_window(&host(), &[press(egui::Key::S, keys), held], &Chords { once: true, ..Default::default() }, &mut window, |_| ((), None));
        assert_eq!(window.keys_out, [crate::keymap::key_name(egui::Key::S, keys)]);

        let mut h = box_dialog_out();
        let dir = h.dir.clone();
        h.app.run("file.save_as", serde_json::json!({"path": dir.join("plate.sc")})).expect("saved once");
        h.app.run("solid.box", serde_json::json!({"length": 5, "width": 5, "height": 5})).expect("a second box");
        assert!(h.app.session.is_dirty(), "changed since");
        h.app.dialog_window.keys_out = window.keys_out;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.session.is_dirty() {
            assert!(std::time::Instant::now() < deadline, "nothing was saved: {:?}", h.app.status);
            h.frames(1);
        }
        assert!(h.app.dialog.as_ref().is_some_and(|d| shows(&h.app.dialog_window, d)), "the dialog is left alone");
    }

    /// (#34244 review) Another design's tab comes to the front before a key of the window has run:
    /// the key runs in neither design, and the status line says so, since the dialog, kept for the
    /// way back, still waits to be confirmed.
    #[test]
    fn a_key_left_behind_by_a_tab_switch_is_reported() {
        let mut h = box_dialog_out();
        h.app.dialog_window.keys_out.push("F9".into());
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).expect("a second design");
        assert!(h.app.dialog_window.keys_out.is_empty());
        let dropped = crate::tr!(&h.app, "ui.dialog_window_keys_dropped").to_owned();
        assert_eq!(status(&h), Some(dropped.as_str()));
        assert!(h.app.session.doc.features.is_empty(), "nothing was made in the new design");

        // So is a click the window has not read yet: it may have been on Apply, which the draft kept
        // for the way back does not show.
        for unread in [false, true] {
            let mut h = box_dialog_out();
            let click = solidcraft_window_gpu::waiting::Waiting { click: unread, ..Default::default() };
            let ctx = h.ctx.clone();
            solidcraft_window_gpu::waiting::set_waiting(&ctx, viewport(), click);
            run_keys(&mut h.app, &ctx);
            crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).expect("a second design");
            assert_eq!(status(&h) == Some(dropped.as_str()), unread);
        }
    }

    /// Keys queued by a window whose dialog has closed since (Esc in the same batch as a bound
    /// Dialog OK, say) are dropped, not run against what is open next (#34244 review).
    #[test]
    fn keys_left_by_a_closed_dialog_run_nothing() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 20})).expect("a box");
        let undo_depth = h.app.session.undo.len();
        h.app.dialog_window.keys_out.push(crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND));
        h.frames(2);
        assert_eq!((h.app.session.undo.len(), h.app.dialog_window.keys_out.len()), (undo_depth, 0));
    }

    /// The command palette, while it holds the keys (a viewport status shown), keeps a design
    /// view's pass from running a held dialog's keys too, as the main window's pass does: a
    /// rebound Dialog OK pressed in the dialog's window is dropped, and the dialog stays open with
    /// the design unchanged (#34244 review). Without the check that pass applied the dialog
    /// behind the palette.
    #[test]
    fn the_command_palette_keeps_a_held_dialogs_keys() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.os_windows.push(viewport());
        crate::keymap::bind(&mut h.app, "ui.dialog_ok", "F9", false).expect("F9 is free");
        h.app.start("solid.box");
        h.frames(2);
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        let opened = h.app.dialog.as_ref().filter(|d| shows(&h.app.dialog_window, d)).map(|d| d.opened);
        assert!(opened.is_some(), "in its own window");
        let undo_depth = h.app.session.undo.len();
        h.app.preferences.viewport_analysis_status = true;
        h.app.ui.palette_open = true;
        h.app.dialog_window.keys_out.push(crate::keymap::key_name(egui::Key::F9, egui::Modifiers::NONE));
        let ctx = h.ctx.clone();
        run_keys_of_held(&mut h.app, &ctx);
        assert!(h.app.dialog_window.keys_out.is_empty(), "the key is dropped");
        h.app.ui.palette_open = false;
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().map(|d| d.opened), opened, "the dialog stays open");
        assert_eq!(h.app.session.undo.len(), undo_depth, "and the design is unchanged");
    }

    /// A rebound Dialog OK pressed in the window applies the dialog, and with nothing of the
    /// dialog's to step back, Undo pressed there undoes the design, as for the docked card
    /// (#34244 review).
    #[test]
    fn dialog_ok_and_the_designs_undo_run_from_the_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.os_windows.push(viewport());
        h.app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 20})).expect("a box");
        let undo_depth = h.app.session.undo.len();
        crate::keymap::bind(&mut h.app, "ui.dialog_ok", "F9", false).expect("F9 is free");
        h.app.start("solid.box");
        h.frames(2);
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        assert!(h.app.dialog.as_ref().is_some_and(|d| shows(&h.app.dialog_window, d)), "in its own window");
        h.app.dialog_window.keys_out.push(crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND));
        h.frames(2);
        assert_eq!(h.app.session.undo.len(), undo_depth - 1, "the design's Undo");
        let features = h.app.session.doc.features.len();
        h.app.dialog_window.keys_out.push("F9".into());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.dialog.is_some() {
            let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
            assert!(refused.is_none() && std::time::Instant::now() < deadline, "Dialog OK did not finish: {refused:?}");
            h.frames(1);
        }
        assert_eq!(h.app.session.doc.features.len(), features + 1, "the key made the box");
    }

    /// A key bound to Dialog Apply (#24180), pressed in the dialog's own window, makes the feature and
    /// leaves the window open for the next one, as it does for a docked dialog: the window hands the key
    /// on, and it is one of the commands that run from there. Extrude, as a Box has no Apply.
    #[test]
    fn dialog_apply_runs_from_the_window_and_keeps_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.os_windows.push(viewport());
        crate::keymap::bind(&mut h.app, "ui.dialog_apply", "F9", false).expect("F9 is free");
        let sketch = h.app.run("sketch.create", serde_json::json!({"plane": "XY"})).expect("a sketch")["sketch"].as_u64().expect("its id");
        h.app.run("sketch.rectangle.two_point", serde_json::json!({"p0": [0, 0], "p1": [20, 10]})).expect("a rectangle");
        h.app.run("sketch.finish", serde_json::json!({})).expect("the sketch is finished");
        crate::dialogs::start_from_sketch(&mut h.app, "solid.extrude", sketch);
        h.frames(2);
        let d = h.app.dialog.as_ref().expect("the Extrude dialog");
        assert!(crate::dialog_drag_undo::chords(&h.app, d).commands.contains(&"F9".to_string()), "the window takes the key");
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        let features = h.app.session.doc.features.len();
        h.app.dialog_window.keys_out.push("F9".into());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.session.doc.features.len() == features || h.app.applying.is_some() {
            let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
            let status = h.app.status.as_ref().map(|(text, _, _)| text.clone());
            assert!(refused.is_none() && std::time::Instant::now() < deadline, "Dialog Apply did not finish: {refused:?}, {status:?}");
            h.frames(1);
        }
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), features + 1, "one extrusion, not one for each frame");
        assert!(h.app.dialog.as_ref().is_some_and(|d| shows(&h.app.dialog_window, d)), "open for the next one, in its window");
    }
}
