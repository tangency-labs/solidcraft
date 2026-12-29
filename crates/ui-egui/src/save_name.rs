//! Asking what to call a design that is saved where the host has no save dialog: the browser's own
//! storage, in Firefox and Safari (#10683). [`SolveApp::pick_save`] opens a small window with the
//! offered name first, and the host's `pick_save` then gets the name typed. A name another stored
//! design has asks before that design is replaced; Enter keeps it.
//!
//! Only a person's Save and Save As ask: a script, the control channel or MCP calls `file.save_as`
//! with its path and never meets the window.

use crate::{SolveApp, ui_kit};

/// The most numbered names tried for the first offer.
const MAX_NUMBERED: usize = 10_000;

type Complete = Box<dyn FnOnce(&mut SolveApp, Option<String>)>;

/// Where a host without a save dialog keeps a file, by its name.
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    /// The path the file is saved at.
    pub path: String,
    /// A file is there already.
    pub taken: bool,
}

/// A save waiting for its name.
pub(crate) struct Ask {
    /// The design that is saved ([`solidcraft_engine::Session::uid`]).
    session: u64,
    /// The name typed, without its extension unless it was typed too.
    text: String,
    /// The extension a name typed without one gets.
    extension: String,
    /// The extensions this save can write.
    extensions: Vec<String>,
    /// The text was selected once, as the window opened.
    selected: bool,
    /// The question whether to replace the stored design is up.
    replacing: bool,
    complete: Complete,
}

/// The file the typed `text` names: its own extension when this save can write it, else
/// `extension`. `None`: no name was typed.
fn file_name(text: &str, extension: &str, extensions: &[String]) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let written = text.rsplit_once('.').is_some_and(|(stem, own)| !stem.trim().is_empty() && extensions.iter().any(|e| e.eq_ignore_ascii_case(own)));
    Some(if written { text.to_string() } else { format!("{text}.{extension}") })
}

/// The name offered first: `stem`, or the first of `stem (2)`, `stem (3)`, ... no other design has.
fn free_stem(stem: &str, is_free: impl Fn(&str) -> bool) -> String {
    std::iter::once(stem.to_string())
        .chain((2..MAX_NUMBERED).map(|n| format!("{stem} ({n})")))
        .find(|name| is_free(name))
        .unwrap_or_else(|| stem.to_string())
}

/// Hold the save of `name` for the name a person types, where the host has no dialog that asks.
/// Gives `complete` back when the host asks itself, or the file is not a design (a download).
pub(crate) fn ask(app: &mut SolveApp, name: &str, extensions: &[&str], complete: Complete) -> Result<(), Complete> {
    let design = extensions.iter().any(|e| [solidcraft_engine::io::DESIGN_EXT, solidcraft_engine::io::DRAWING_EXT].contains(e));
    let Some(stored) = app.services.stored_file.as_ref().filter(|_| design) else { return Err(complete) };
    let Some((stem, extension)) = name.rsplit_once('.') else { return Err(complete) };
    let own = app.services.save_dialog_own.borrow();
    let text = free_stem(stem, |stem| {
        let at = stored(&format!("{stem}.{extension}"));
        !at.taken || own.contains(&at.path)
    });
    drop(own);
    app.save_name = Some(Ask {
        session: app.session.uid,
        text,
        extension: extension.to_string(),
        extensions: extensions.iter().map(|e| e.to_string()).collect(),
        selected: false,
        replacing: false,
        complete,
    });
    Ok(())
}

/// What the typed name comes to.
enum Verdict {
    /// Nothing typed.
    Empty,
    /// The name is free, or the design's own file has it.
    Free,
    /// Another stored design has it.
    Taken(String),
    /// Another stored design has it, and that design is open in another tab.
    Open,
}

fn verdict(app: &SolveApp, file: Option<&str>) -> Verdict {
    let Some(file) = file else { return Verdict::Empty };
    let Some(at) = app.services.stored_file.as_ref().map(|stored| stored(file)) else { return Verdict::Free };
    if !at.taken || app.services.save_dialog_own.borrow().contains(&at.path) {
        return Verdict::Free;
    }
    let open = crate::documents::open_sessions(app)
        .into_iter()
        .any(|s| s.uid != app.session.uid && s.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &at.path)));
    if open { Verdict::Open } else { Verdict::Taken(at.path) }
}

/// The file the text typed so far names, and what that comes to.
fn named(app: &SolveApp, ask: &Ask) -> (Option<String>, Verdict) {
    let file = file_name(&ask.text, &ask.extension, &ask.extensions).map(|file| crate::file_picker::offered_file_name(&file, cfg!(windows)));
    let verdict = verdict(app, file.as_deref());
    (file, verdict)
}

/// The window, while a save waits for its name.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut ask) = app.save_name.take() else { return };
    if ask.session != app.session.uid {
        // Another design is shown: this save has nothing to write any more.
        (ask.complete)(app, None);
        return;
    }
    let (file, verdict) = named(app, &ask);
    if ask.replacing {
        let (Some(file), Verdict::Taken(path)) = (file, verdict) else {
            ask.replacing = false;
            app.save_name = Some(ask);
            ctx.request_repaint();
            return;
        };
        match replace_question(app, ctx, &file) {
            None => app.save_name = Some(ask),
            Some(false) => {
                (ask.replacing, ask.selected) = (false, false);
                app.save_name = Some(ask);
                ctx.request_repaint();
            }
            // The host replaces the design's own files only: this one was just agreed to.
            Some(true) => {
                app.services.save_dialog_own.borrow_mut().push(path);
                app.pick_save_host(&file, &ask.extensions, ask.complete);
            }
        }
        return;
    }
    let valid = matches!(verdict, Verdict::Free | Verdict::Taken(_));
    // The field keeps the keyboard, so Enter comes from it and not from the window.
    let mut entered = false;
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_save_name"), "save", tr!(app, "ui.save_as"))
        .actions(tr!(app, "ui.save"), tr!(app, "ui.cancel"), None)
        .show(ctx, valid, |ui| {
            entered = ui_kit::row(ui, app.tr_label("Name"), |ui| ui_kit::focused_text_field(ui, &mut ask.text, ""));
            match (&verdict, file.as_deref()) {
                (Verdict::Open, Some(file)) => {
                    ui_kit::text(ui, &tr!(app, "save_name.open", file = file), ui_kit::Text::Report("save_name_open", true));
                }
                (Verdict::Taken(_), Some(file)) => {
                    ui_kit::text(ui, &tr!(app, "save_name.taken", file = file), ui_kit::Text::Report("save_name_taken", false));
                }
                _ => {}
            }
            ui_kit::text(ui, tr!(app, "save_name.where"), ui_kit::Text::Report("save_name_where", false));
        });
    if !ask.selected
        && let Some(id) = ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("sc_focused_editor"))).filter(|id| ctx.memory(|m| m.has_focus(*id)))
    {
        ui_kit::select_all_text(ctx, id, &ask.text);
        ask.selected = true;
    }
    // The field may have taken text in the frame that answers: the answer is about that text.
    let (file, verdict) = named(app, &ask);
    let valid = matches!(verdict, Verdict::Free | Verdict::Taken(_));
    let action = if entered && action == ui_kit::Action::None { ui_kit::Action::Ok } else { action };
    match (action, file) {
        (ui_kit::Action::Ok, Some(file)) if valid => {
            if matches!(verdict, Verdict::Taken(_)) {
                ask.replacing = true;
                app.save_name = Some(ask);
                ctx.request_repaint();
            } else {
                app.pick_save_host(&file, &ask.extensions, ask.complete);
            }
        }
        (ui_kit::Action::Ok, _) => app.save_name = Some(ask),
        (ui_kit::Action::Cancel, _) => (ask.complete)(app, None),
        _ if closed => (ask.complete)(app, None),
        _ => app.save_name = Some(ask),
    }
}

/// Ask whether the stored design `file` is replaced; `None` until it is answered. Enter keeps the
/// stored design: the Enter that saved under its name may still be held.
fn replace_question(app: &SolveApp, ctx: &egui::Context, file: &str) -> Option<bool> {
    let title = tr!(app, "save_name.replace_title", file = file);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_save_name_replace"), "save", &title)
        .tone(ui_kit::Tone::Warning)
        .actions(app.tr_label("Replace"), tr!(app, "ui.cancel"), None)
        .selected(ui_kit::Action::Cancel)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, tr!(app, "save_name.replace_detail"), ui_kit::Text::Report("save_name_replace", false));
        });
    match action {
        ui_kit::Action::Ok => Some(true),
        ui_kit::Action::None if !closed => None,
        _ => Some(false),
    }
}

#[cfg(test)]
#[path = "save_name_tests.rs"]
mod tests;
