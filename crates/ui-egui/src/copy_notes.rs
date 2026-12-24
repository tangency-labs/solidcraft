//! A design with saved notes written to another file (#33142): the notes hold what the person asked
//! the Assistant, in their own words, so before Save As, Save a Copy, the first save of a duplicate
//! or a file made to pass on (Download design, Export JSON, a copy sent to an app) writes them to a
//! second file, the window asks whether they go along.
//!
//! A saved copy becomes the open design, so leaving them out takes them out of it as well, once the
//! copy is written (`file.save_as` with `design_notes: false`); a save that fails leaves them. With
//! a file to pass on the open design keeps its notes. A bug report never holds them, so it asks
//! nothing.
//!
//! Only the window's own commands ask. A script or agent gives the command its answer.

use serde_json::{Value, json};
use solidcraft_engine::io::vfs;

use crate::SolveApp;
use crate::open_elsewhere::file_name;
use crate::ui_kit;

/// What the question was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Include,
    LeaveOut,
    Cancel,
}

/// What goes on once it is answered.
enum Waiting {
    /// `file.save_as` with these parameters.
    SaveAs(Value),
    /// `file.package` with these.
    Package(Value),
    /// `file.export` of the design as JSON with these.
    Export(Value),
    /// `file.send_to_app` of the design file with these.
    Send(Value),
    Download,
}

/// A question waiting for its answer, about the design it was asked for: another design in the
/// window by then is never written to the file chosen for this one.
pub(crate) struct Question {
    waiting: Waiting,
    uid: u64,
    document_id: String,
}

impl Question {
    fn is_about(&self, session: &solidcraft_engine::Session) -> bool {
        self.uid == session.uid && self.document_id == session.document_id
    }
}

fn ask(app: &mut SolveApp, waiting: Waiting) {
    app.copy_notes = Some(Question { waiting, uid: app.session.uid, document_id: app.session.document_id.clone() });
}

fn has_notes(app: &SolveApp) -> bool {
    !app.session.doc.design_notes.entries.is_empty()
}

/// Whether a save of the design to `path` writes its notes to a second file: it has a file of its
/// own and `path` is another one, or it is a duplicate, whose original has them. Any other design's
/// first save asks nothing: its notes are in no file yet.
fn copies_notes(app: &SolveApp, path: &str) -> bool {
    has_notes(app) && app.session.path.as_deref().map_or(app.session.duplicate_of.is_some(), |own| !vfs::same_file(own, path))
}

/// Save As with `params`, whose `path` the person chose. True while the save is under way or the
/// question waits for its answer.
pub(crate) fn save_as(app: &mut SolveApp, params: Value) -> bool {
    if params.get("path").and_then(Value::as_str).is_some_and(|path| copies_notes(app, path)) {
        ask(app, Waiting::SaveAs(params));
        return true;
    }
    crate::save_job::start(app, "file.save_as", params)
}

/// Download design.
pub(crate) fn download(app: &mut SolveApp) {
    if has_notes(app) { ask(app, Waiting::Download) } else { crate::toolbar::send_download(app, true) }
}

/// `file.package` with `params`, for a Package window that did not ask.
pub(crate) fn package(app: &mut SolveApp, params: Value) {
    if has_notes(app) { ask(app, Waiting::Package(params)) } else { crate::dialogs_package::send(app, params) }
}

/// File › Export › JSON.
pub(crate) fn export(app: &mut SolveApp, params: Value) {
    if has_notes(app) { ask(app, Waiting::Export(params)) } else { crate::toolbar::send_export(app, params) }
}

/// Send to App with `params`, which sends the design file when it names no bodies.
pub(crate) fn send_to_app(app: &mut SolveApp, params: Value) {
    if params.get("bodies").is_none() && has_notes(app) {
        ask(app, Waiting::Send(params));
    } else {
        crate::dialogs_save_mesh::send_to_app(app, params);
    }
}

/// What the question says for the open design, and whether leaving out deletes notes the original's
/// file does not have.
fn detail(app: &SolveApp, waiting: &Waiting) -> (String, bool) {
    let params = match waiting {
        // The copy an app is sent gets its version number when it is written.
        Waiting::Download | Waiting::Send(_) => return (tr!("document.copy_notes_sent", copy = &crate::toolbar::download_name(app)), false),
        Waiting::Package(params) | Waiting::Export(params) => {
            let copy = file_name(params["path"].as_str().unwrap_or_default());
            return (tr!("document.copy_notes_sent", copy = &copy), false);
        }
        Waiting::SaveAs(params) => params,
    };
    let copy = file_name(params["path"].as_str().unwrap_or_default());
    let Some(own) = app.session.path.as_deref() else {
        let original = app.session.duplicate_of.clone().unwrap_or_default();
        return (tr!("document.copy_notes_duplicate", copy = &copy, original = &original), false);
    };
    let saved = &app.session.saved_doc().design_notes.entries;
    let unsaved = app.session.doc.design_notes.entries.iter().any(|note| !saved.contains(note));
    (tr!("document.copy_notes_detail", copy = &copy, original = &file_name(own)), unsaved)
}

/// The question, while one waits.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let Some(question) = app.copy_notes.as_ref() else { return };
    if !question.is_about(&app.session) {
        return answer(app, Answer::Cancel);
    }
    let (detail, unsaved) = detail(app, &question.waiting);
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

/// Act on the answer; for a design no longer in the window, any answer is Cancel. A save that
/// answers "save changes?" on close or quit goes on from here, or ends cancelled with the design
/// still open.
pub fn answer(app: &mut SolveApp, answer: Answer) {
    let Some(question) = app.copy_notes.take() else { return };
    let notes = answer == Answer::Include;
    if answer == Answer::Cancel || !question.is_about(&app.session) {
        return crate::documents::saved_for_close(app);
    }
    let with_answer = |mut params: Value| {
        if !notes {
            params["design_notes"] = json!(false);
        }
        params
    };
    match question.waiting {
        // A save under way answers a closing tab when it ends.
        Waiting::SaveAs(params) => {
            if !crate::save_job::start(app, "file.save_as", with_answer(params)) {
                crate::documents::saved_for_close(app);
            }
        }
        Waiting::Package(params) => crate::dialogs_package::send(app, with_answer(params)),
        Waiting::Export(params) => crate::toolbar::send_export(app, with_answer(params)),
        Waiting::Send(params) => crate::dialogs_save_mesh::send_to_app(app, with_answer(params)),
        Waiting::Download => crate::toolbar::send_download(app, notes),
    }
}
