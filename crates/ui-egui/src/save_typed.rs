//! Ctrl+S and Ctrl+Shift+S while a text box has the keyboard (#42084). The box takes its value
//! first, as it does when it is left, then the design is saved with it. A value that can't be
//! taken is said so and nothing is saved: a file with the old value would look like a save of
//! the new one.

use crate::SolveApp;
use crate::ui_kit;
use serde_json::json;

/// A save asked for from inside a text box, until its value is in.
pub(crate) struct SaveTyped {
    as_new: bool,
    /// The design and the window it was asked in.
    design: u64,
    window: egui::ViewportId,
    stage: Stage,
    /// The operations that carry typed values into the design and still compute off the window
    /// thread, or wait their turn ([`crate::deferred`]).
    changes: Vec<u64>,
    /// Why one of them was refused.
    refused: Option<String>,
}

#[derive(Clone, Copy)]
enum Stage {
    /// The box still reads the keys that came with the save's.
    Typing,
    /// The box has given the keyboard up, and took or refused its value as it was drawn. `status`
    /// and `serial`: what the status line showed and which operations had been asked for before.
    Left { field: Option<egui::Id>, status: u64, serial: u64 },
    /// Its value waits for `changes`.
    Computing,
}

/// Take a fresh Ctrl+S or Ctrl+Shift+S that a text box would otherwise keep from the design.
pub(crate) fn key(app: &mut SolveApp, ctx: &egui::Context) {
    // An editing embed's host has its own Save, and the Home screen reads the keys itself.
    if app.embed_editor || !crate::toolbar::design_shown(app) {
        return;
    }
    let pressed = ctx.input(|input| {
        crate::keymap::chord_keys(input)
            .into_iter()
            .find(|c| c.key == egui::Key::S && c.pressed && !c.repeat && c.modifiers.command && !c.modifiers.alt)
            .map(|c| c.modifiers.shift)
    });
    let Some(as_new) = pressed else { return };
    let design = app.session.uid;
    // A save still waiting for another box's value becomes this one, which waits for both.
    let (mut changes, refused) =
        app.save_typed.take().filter(|asked| asked.design == design).map(|asked| (asked.changes, asked.refused)).unwrap_or_default();
    // So is a value typed in a box left before, whose change still computes or waits its turn.
    let running = app.deferred.as_ref().map(|job| (&job.command.0, job.serial));
    let queued = app.deferred_queue.iter().map(|(id, _, serial)| (id, *serial));
    for (id, serial) in running.into_iter().chain(queued) {
        if id == "parameters.change" && !changes.contains(&serial) {
            changes.push(serial);
        }
    }
    app.save_typed = Some(SaveTyped { as_new, design, window: ctx.viewport_id(), stage: Stage::Typing, changes, refused });
    ctx.request_repaint();
}

/// The outcome of the operation `serial`: a save waiting for it goes on, or says why it can't.
pub(crate) fn heavy_finished(app: &mut SolveApp, serial: u64, result: &Result<serde_json::Value, String>) {
    let Some(asked) = app.save_typed.as_mut() else { return };
    let Some(at) = asked.changes.iter().position(|change| *change == serial) else { return };
    asked.changes.swap_remove(at);
    if let Err(error) = result {
        asked.refused.get_or_insert_with(|| crate::friendly_error("parameters.change", error));
    }
}

/// Carry on with a save waiting for a typed value, before the frame's shortcuts. True on the frame
/// that takes the keyboard from the box: its keys are no shortcuts.
pub(crate) fn step(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let window = ctx.viewport_id();
    // With another design shown meanwhile it waits for its own.
    let design = app.session.uid;
    // A box of the dialog's own window hands its value over there ([`in_dialog_window`]). The rest is
    // done here, and all of it once the dialog has closed or docked (#34244 review).
    let moved_out = app.dialog.as_ref().is_some_and(|d| crate::dialog_window::shows(&app.dialog_window, d));
    let left_there = |asked: &SaveTyped| asked.window == crate::dialog_window::viewport() && (!moved_out || matches!(asked.stage, Stage::Computing));
    let Some(mut asked) = app.save_typed.take_if(|asked| (asked.window == window || left_there(asked)) && asked.design == design) else {
        return false;
    };
    let form = app.dialog.is_some() || app.tool.is_some();
    if let Some(left) = hand_over(app, ctx, &mut asked, form) {
        app.save_typed = Some(asked);
        ctx.request_repaint();
        return left;
    }
    if let Some(why) = asked.refused.take() {
        say_not_saved(app, &why);
    } else if asked.changes.iter().any(|change| !app.heavy_waiting(*change)) {
        // Cancelled: the value is dropped, and a save would write the old one.
    } else if !asked.changes.is_empty() {
        app.save_typed = Some(asked);
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    } else if asked.as_new {
        crate::toolbar::save_as(app);
    } else {
        crate::toolbar::save(app);
    }
    false
}

/// [`key`] and [`step`] for a box of the dialog's own window, before that window draws its card: its
/// keyboard is known in its pass alone. The save itself is [`step`]'s, with the dialog back in the app.
/// `free`: nothing else holds the app's input. With no box there the window queues the key with its
/// others (#34244 review).
pub(crate) fn in_dialog_window(app: &mut SolveApp, ctx: &egui::Context, free: bool) {
    let (window, design) = (ctx.viewport_id(), app.session.uid);
    if window != crate::dialog_window::viewport() {
        return;
    }
    let waits = |asked: &mut SaveTyped| asked.window == window && asked.design == design && !matches!(asked.stage, Stage::Computing);
    if let Some(mut asked) = app.save_typed.take_if(waits) {
        hand_over(app, ctx, &mut asked, true);
        app.save_typed = Some(asked);
    }
    if free && ctx.memory(|memory| memory.focused().is_some()) && !egui::Popup::is_any_open(ctx) && !ui_kit::Menu::any_open(ctx) {
        key(app, ctx);
    }
    if app.save_typed.is_some() {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// Whether a save asked for in a box of the dialog's own window, of the design the app holds, still takes that
/// box's value: the window stays until it has, since the docked card's boxes are others (#34244 review).
pub(crate) fn takes_value(app: &SolveApp) -> bool {
    app.save_typed.as_ref().is_some_and(|asked| {
        asked.window == crate::dialog_window::viewport() && asked.design == app.session.uid && !matches!(asked.stage, Stage::Computing)
    })
}

/// The box of the dialog's own window that gave its value to a save in the frame before: it has the
/// keyboard again before that window reads its keys, which are still the box's.
pub(crate) fn box_left(app: &SolveApp) -> Option<egui::Id> {
    match app.save_typed.as_ref()? {
        SaveTyped { window, stage: Stage::Left { field, .. }, .. } if *window == crate::dialog_window::viewport() => *field,
        _ => None,
    }
}

/// Take the keyboard from the box, and on a later frame ask what became of its value, in an open
/// command's `form` or not. Until the box has handed it over: whether this frame took the keyboard.
fn hand_over(app: &mut SolveApp, ctx: &egui::Context, asked: &mut SaveTyped, form: bool) -> Option<bool> {
    match asked.stage {
        Stage::Typing => {
            // What is typed right behind the keys is still the box's, and no value is taken while
            // a file is read or written.
            let left = !typing(ctx) && !app.file_operation_runs();
            if left {
                let (status, serial) = (app.notice_frame.status_revision, crate::operations::serial());
                asked.stage = Stage::Left { field: ui_kit::leave_typed(ctx), status, serial };
            }
            return Some(left);
        }
        Stage::Left { field, status, serial } => {
            hand_back(ctx, field);
            let (refused, expression) = ui_kit::take_typed(ctx);
            let error = || {
                let (text, _, error) = app.status.as_ref()?;
                (*error && app.notice_frame.status_revision != status).then(|| text.clone())
            };
            let refused = refused.or_else(error).or_else(|| expression.filter(|_| form).and_then(|text| unreadable(app, &text)));
            asked.refused = asked.refused.take().or(refused);
            let running = app.deferred.as_ref().map(|job| job.serial);
            let queued = app.deferred_queue.iter().map(|(_, _, serial)| *serial);
            asked.changes.extend(running.into_iter().chain(queued).filter(|change| *change > serial));
            asked.stage = Stage::Computing;
        }
        Stage::Computing => {}
    }
    None
}

fn typing(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| match event {
            egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Ime(_) => true,
            egui::Event::Key { pressed, modifiers, .. } => *pressed && !modifiers.command,
            _ => false,
        })
    })
}

/// The keyboard goes back to the box the save took it from, its caret where it was, unless the box
/// closed or something else has the keyboard by now.
pub(crate) fn hand_back(ctx: &egui::Context, field: Option<egui::Id>) {
    if let Some(field) = field
        && ctx.memory(|memory| memory.focused().is_none())
        && ctx.read_response(field).is_some()
    {
        ui_kit::keep_caret(ctx, field);
        ctx.memory_mut(|memory| memory.request_focus(field));
    }
}

/// Why the text left in the open command's box can't be read, if it can't. A list (`10 mm; 20 mm`)
/// or a ratio (`1:16`) is not one expression: each of its values is read by itself.
fn unreadable(app: &mut SolveApp, text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let why = no_value(app, text)?;
    // Empty entries between semicolons are dropped, as a spacing list drops them.
    let reads = text.contains([';', ':', ','])
        && text.split(';').map(str::trim).filter(|entry| !entry.is_empty()).all(|entry| {
            no_value(app, entry).is_none()
                || (entry.contains([':', ',']) && entry.split([':', ',']).all(|value| no_value(app, value.trim()).is_none()))
        });
    (!reads).then_some(why)
}

/// Why the expression `text` has no value, if it has none.
pub(crate) fn no_value(app: &mut SolveApp, text: &str) -> Option<String> {
    match app.session.execute("expr.evaluate", &json!({"expression": text})) {
        Ok(reply) if reply["ok"].as_bool() == Some(false) => Some(reply["error"].as_str().unwrap_or_default().to_owned()),
        Ok(_) => None,
        Err(error) => Some(error.to_string()),
    }
}

fn say_not_saved(app: &mut SolveApp, why: &str) {
    let text = if why.is_empty() {
        tr!(app, "ui.save_typed_unreadable").to_owned()
    } else {
        tr!(app, "ui.save_typed_refused", reason = &crate::i18n::tr_diagnostic(why))
    };
    // In a small window Parameters lies over the messages: its own error line says it too.
    if let Some(params) = app.params.as_mut() {
        params.error = Some(text.clone());
    }
    app.set_localized_status(text, true);
}
