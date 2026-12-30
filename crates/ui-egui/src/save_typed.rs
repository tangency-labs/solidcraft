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
}

#[derive(Clone, Copy)]
enum Stage {
    /// The box still reads the keys that came with the save's.
    Typing,
    /// The box has given the keyboard up, and took or refused its value as it was drawn.
    Left { field: Option<egui::Id>, since: Since },
    /// The value's change computes off the window thread ([`crate::deferred`]).
    Computing(Since),
}

/// When the box was left: what the status line showed and which operations had been asked for.
#[derive(Clone, Copy)]
struct Since {
    status: u64,
    serial: u64,
}

impl Since {
    fn now(app: &SolveApp) -> Since {
        Since { status: app.notice_frame.status_revision, serial: crate::operations::serial() }
    }

    /// Whether a change asked for since is still computing or waits its turn.
    fn computing(self, app: &SolveApp) -> bool {
        app.deferred.as_ref().is_some_and(|job| job.serial > self.serial) || app.deferred_queue.iter().any(|(_, _, serial)| *serial > self.serial)
    }

    /// The error the status line has shown since, if any.
    fn error(self, app: &SolveApp) -> Option<String> {
        let (text, _, error) = app.status.as_ref()?;
        (*error && app.notice_frame.status_revision != self.status).then(|| text.clone())
    }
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
    if let Some(as_new) = pressed {
        app.save_typed = Some(SaveTyped { as_new, design: app.session.uid, window: ctx.viewport_id(), stage: Stage::Typing });
        ctx.request_repaint();
    }
}

/// Carry on with a save waiting for a typed value, before the frame's shortcuts. True on the frame
/// that takes the keyboard from the box: its keys are no shortcuts.
pub(crate) fn step(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let window = ctx.viewport_id();
    // With another design shown meanwhile it waits for its own.
    let design = app.session.uid;
    let Some(asked) = app.save_typed.take_if(|asked| asked.window == window && asked.design == design) else { return false };
    let SaveTyped { as_new, stage, .. } = asked;
    let since = match stage {
        Stage::Typing => {
            // What is typed right behind the keys is still the box's, and no value is taken while
            // a file is read or written.
            if typing(ctx) || app.file_operation_runs() {
                app.save_typed = Some(asked);
                ctx.request_repaint();
                return false;
            }
            let since = Since::now(app);
            let field = ui_kit::leave_typed(ctx);
            app.save_typed = Some(SaveTyped { stage: Stage::Left { field, since }, ..asked });
            ctx.request_repaint();
            return true;
        }
        Stage::Left { field, since } => {
            hand_back(ctx, field);
            let (refused, expression) = ui_kit::take_typed(ctx);
            let refused = refused.or_else(|| expression.and_then(|text| unreadable(app, &text)));
            if let Some(why) = refused.or_else(|| since.error(app)) {
                say_not_saved(app, &why);
                return false;
            }
            since
        }
        Stage::Computing(since) => {
            if let Some(why) = since.error(app).filter(|_| !since.computing(app)) {
                say_not_saved(app, &why);
                return false;
            }
            since
        }
    };
    if since.computing(app) {
        app.save_typed = Some(SaveTyped { stage: Stage::Computing(since), ..asked });
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    } else if as_new {
        crate::toolbar::save_as(app);
    } else {
        crate::toolbar::save(app);
    }
    false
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
fn hand_back(ctx: &egui::Context, field: Option<egui::Id>) {
    if let Some(field) = field
        && ctx.memory(|memory| memory.focused().is_none())
        && ctx.read_response(field).is_some()
    {
        ui_kit::keep_caret(ctx, field);
        ctx.memory_mut(|memory| memory.request_focus(field));
    }
}

/// Why the expression left in the open command's box has no value, if it has none. A list or a
/// ratio (`1:16`) is not one expression: only the command can read it.
fn unreadable(app: &mut SolveApp, text: &str) -> Option<String> {
    let text = text.trim();
    if (app.dialog.is_none() && app.tool.is_none()) || text.is_empty() || text.contains([':', ',']) {
        return None;
    }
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
    app.set_localized_status(text, true);
}
