//! Also save as STL, 3MF and STEP, per design (Design Properties, all off by default; the
//! design's own `also_export` property): once the window's Save, Save As or Save All, or an
//! agent's save, has written a design to its file, the design is exported beside it with the
//! same base name, one file per format the design has ticked
//! (`solidcraft_engine::cmd::also_export`). The exports run on a worker after the design file is
//! safely written, so the save itself is never held up; a failed export is said on the status
//! line and in Messages, and the save stays done. Autosave writes only the recovery copy, never
//! the design's file, so it writes no exports either; an untitled design has no file to put
//! them beside.

use serde_json::Value;
use solidcraft_engine::Session;
use solidcraft_engine::schema::save::AlsoExported;

use crate::SolveApp;

/// The save command's own params from the window: the design's Also save as files are left to
/// [`after_save`], on a worker of their own, so the save does not wait for them. A save that
/// names its own `also_export` keeps it.
pub(crate) fn not_in_the_save(params: &mut Value) {
    if let Some(given) = params.as_object_mut()
        && given.get("also_export").is_none_or(Value::is_null)
    {
        given.insert("also_export".into(), Value::Array(Vec::new()));
    }
}

/// The exports of one save: being written, or waiting for an earlier save of the same design
/// to finish writing its own, so the files beside it end up as the latest save left them.
pub(crate) struct Running {
    path: String,
    #[cfg(not(target_arch = "wasm32"))]
    done: Option<std::sync::mpsc::Receiver<Vec<AlsoExported>>>,
    waiting: Option<Job>,
}

struct Job {
    copy: Session,
    formats: Vec<&'static str>,
    writer: Option<&'static str>,
    flat_faces: Option<&'static str>,
    language: String,
    #[cfg(not(target_arch = "wasm32"))]
    files: solidcraft_engine::io::vfs::ThreadContext,
}

/// Start the exports for a save that wrote `copy` (the session the save ran on, now its file's)
/// with `params` (an agent's, as it sent them). Nothing when the design has ticked no format,
/// the save named its own `also_export` (the command wrote those), the design has no file, or
/// this is the browser.
pub(crate) fn after_save(app: &mut SolveApp, copy: Session, params: Option<&Value>) {
    if params.is_some_and(|p| p.get("also_export").is_some_and(|v| !v.is_null())) {
        return;
    }
    let formats = copy.doc.metadata.also_export();
    let Some(path) = copy.path.clone().filter(|_| !formats.is_empty() && !cfg!(target_arch = "wasm32")) else { return };
    // STEP as File › Export writes it: cadmpeg's writer while that preference is on.
    let writer = app.preferences.cadmpeg_export.then_some("cadmpeg");
    // STL and 3MF with the Flat faces last chosen in Save As Mesh; Shaped is the export's default.
    let flat_faces = (app.preferences.save_mesh_flat_faces == "compact").then_some("compact");
    let job = Job {
        copy,
        formats,
        writer,
        flat_faces,
        language: app.preferences.language.clone(),
        #[cfg(not(target_arch = "wasm32"))]
        files: solidcraft_engine::io::vfs::ThreadContext::current(),
    };
    // A newer save of the same design waits for the one still writing; it replaces any older
    // save that was waiting, which has nothing left to add.
    if let Some(running) = app.also_exports.iter_mut().find(|r| crate::documents::same_path(&r.path, &path)) {
        running.waiting = Some(job);
        return;
    }
    let running = start(path, job);
    app.also_exports.push(running);
}

fn start(path: String, job: Job) -> Running {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let design = path.clone();
        let started = crate::worker::spawn_job("also-export", (job, tx), move |(job, tx)| {
            let Job { mut copy, formats, writer, flat_faces, language, files } = job;
            let _language = solidcraft_ui_text::scope(&language);
            let written = files.run(|| solidcraft_engine::cmd::also_export::export_beside(&mut copy, &design, &formats, writer, flat_faces));
            let _ = tx.send(written);
        });
        if let Err(((job, tx), error)) = started {
            // Said like any failed export: the files beside the design are still the last save's.
            let _ = tx.send(solidcraft_engine::cmd::also_export::not_started(&job.copy, &path, &job.formats, &error));
        }
        Running { path, done: Some(rx), waiting: None }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = job;
        Running { path, waiting: None }
    }
}

/// Take up finished exports: each that failed is said with its format and why; a waiting save
/// of the same design then starts. Asks for frames while any are being written.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    take_up(app, false);
    if !app.also_exports.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// [`tick`]'s work; `wait`: until every export, waiting ones included, is written.
fn take_up(app: &mut SolveApp, wait: bool) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::mpsc::TryRecvError;
        let mut i = 0;
        while i < app.also_exports.len() {
            let finished = match app.also_exports[i].done.as_ref() {
                Some(rx) if wait => rx.recv().ok(),
                Some(rx) => match rx.try_recv() {
                    Ok(written) => Some(written),
                    Err(TryRecvError::Empty) => {
                        i += 1;
                        continue;
                    }
                    Err(TryRecvError::Disconnected) => None,
                },
                None => None,
            };
            // `None`: the worker stopped, and wrote nothing.
            for failed in finished.iter().flatten().filter(|e| e.error.is_some()) {
                report_failure(app, failed);
            }
            let done = app.also_exports.remove(i);
            if let Some(job) = done.waiting {
                app.also_exports.insert(i, start(done.path, job));
                if !wait {
                    i += 1;
                }
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = wait;
        app.also_exports.clear();
    }
}

/// Wait for every export being written and take them up, as [`tick`] does once each is done.
pub(crate) fn finish(app: &mut SolveApp) {
    take_up(app, true);
}

fn report_failure(app: &mut SolveApp, failed: &AlsoExported) {
    let format = match failed.format.as_str() {
        "stl" => "STL",
        "3mf" => "3MF",
        "step" => "STEP",
        other => other,
    };
    let error = crate::i18n::tr_diagnostic(failed.error.as_deref().unwrap_or_default());
    let text = tr!(app, "ui.also_save_failed", format = format, path = crate::display_user_path(&failed.path), error = &error);
    app.set_localized_status(text, true);
}

#[cfg(test)]
#[path = "also_export_tests.rs"]
mod tests;
