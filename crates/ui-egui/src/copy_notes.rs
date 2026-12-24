//! Save As and Save a Copy of a design with saved notes (#33142): the notes hold what the person
//! asked the Assistant, in their own words, so before such a design is saved under a new name the
//! window asks whether they go along. The saved copy becomes the open design, so leaving them out
//! takes them out of it as well, once the copy is written (`file.save_as` with
//! `design_notes: false`); a save that fails leaves them.
//!
//! Only the window's own Save As asks. A script or agent gives `file.save_as` its answer.

use serde_json::{Value, json};
use solidcraft_engine::io::vfs;

use crate::SolveApp;
use crate::ui_kit;

/// What the question was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Include,
    LeaveOut,
    Cancel,
}

/// Whether a save of the design to `path` asks first: it has saved notes and a file of its own,
/// and `path` is another one. A design's first save takes nothing to a second file.
fn asks(app: &SolveApp, path: &str) -> bool {
    !app.session.doc.design_notes.entries.is_empty() && app.session.path.as_deref().is_some_and(|own| !vfs::same_file(own, path))
}

/// Save As with `params`, whose `path` the person chose. True while the save is under way or the
/// question waits for its answer.
pub(crate) fn save_as(app: &mut SolveApp, params: Value) -> bool {
    if params.get("path").and_then(Value::as_str).is_some_and(|path| asks(app, path)) {
        app.copy_notes = Some(params);
        return true;
    }
    crate::save_job::start(app, "file.save_as", params)
}

/// The question, while one waits.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(path) = app.copy_notes.as_ref().map(|params| params["path"].as_str().unwrap_or_default().to_owned()) else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let original = app.session.path.as_deref().map(crate::open_elsewhere::file_name).unwrap_or_default();
    let detail = tr!("document.copy_notes_detail", copy = &crate::open_elsewhere::file_name(&path), original = &original);
    // Leaving out a note the original was never saved with deletes it: say so.
    let saved = &app.session.saved_doc().design_notes.entries;
    let unsaved = app.session.doc.design_notes.entries.iter().any(|note| !saved.contains(note));
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_copy_notes"), "save", tr!("document.copy_notes"))
        .actions(tr!("document.copy_notes_include"), tr!("ui.cancel"), Some(tr!("document.copy_notes_leave_out")))
        .secondary_left()
        .selected(ui_kit::Action::Ok)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &detail, ui_kit::Text::Report("copy_notes", false));
            if unsaved {
                ui_kit::text(ui, tr!("document.copy_notes_unsaved"), ui_kit::Text::Report("copy_notes_unsaved", false));
            }
        });
    let mut given = match action {
        ui_kit::Action::Ok => Some(Answer::Include),
        ui_kit::Action::Apply => Some(Answer::LeaveOut),
        ui_kit::Action::Cancel => Some(Answer::Cancel),
        ui_kit::Action::None => closed.then_some(Answer::Cancel),
    };
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        given = Some(Answer::Cancel);
        app.esc_handled = true;
    }
    if let Some(given) = given {
        answer(app, given);
    }
}

/// Act on the answer. A save that answers "save changes?" on close or quit goes on from here, or
/// ends cancelled with the design still open.
pub fn answer(app: &mut SolveApp, answer: Answer) {
    let Some(mut params) = app.copy_notes.take() else { return };
    if answer == Answer::LeaveOut {
        params["design_notes"] = json!(false);
    }
    // A save under way answers a closing tab when it ends.
    if answer == Answer::Cancel || !crate::save_job::start(app, "file.save_as", params) {
        crate::documents::saved_for_close(app);
    }
}
