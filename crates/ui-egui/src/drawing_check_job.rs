//! The ribbon's Check Drawing beside the window (#33686): a check draws every view not drawn yet,
//! seconds on a large drawing, so it runs on a copy of the session that shows the drawing as the
//! window does, and the window then keeps the views the copy drew
//! ([`solidcraft_engine::Session::take_drawing_read`]), so the next check draws only what changed.
//! One quicker than the app's wait answers at once; a longer one is a row of the operations panel,
//! whose X drops its result. A drawing changed meanwhile is checked again; another design tab,
//! another drawing or none drops the check. A dropped check's worker runs to its end, so the next
//! check is queued until then: one check runs at a time. Agents' and scripts' `drawing.check` does
//! not come here.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::progress::Progress;

use crate::SolveApp;
use crate::operations::{Outcome, ended};
use crate::ui_kit;

const CHECK: &str = "drawing.check";

/// The copy the check ran on, and its reply.
pub(crate) type Checked = (Session, Result<Value, String>);

/// What a check was asked of.
#[derive(Clone, Copy, PartialEq)]
struct Asked {
    session: u64,
    drawing: Option<u64>,
    revision: u64,
    /// A deferred drawing showing its views as they were: an update changes no revision.
    held: bool,
}

impl Asked {
    fn of(app: &SolveApp) -> Self {
        let s = &app.session;
        Asked { session: s.uid, drawing: s.open_drawing, revision: s.revision, held: s.drawing_is_held() }
    }
}

/// A check's thread: its answer, and the progress a drop marks cancelled.
pub(crate) struct Worker {
    done: Receiver<Checked>,
    progress: Arc<Progress>,
}

/// A Check Drawing asked for and not answered.
pub(crate) struct Checking {
    /// `None` while it is queued behind a dropped check's worker.
    worker: Option<Worker>,
    /// Names the operations-panel row.
    serial: u64,
    /// Since when (ms), for the computing toast.
    pub(crate) started: f64,
    asked: Asked,
}

impl Checking {
    pub(crate) fn queued(&self) -> bool {
        self.worker.is_none()
    }
}

/// The operations-panel row's key for `c`.
pub(crate) fn key(c: &Checking) -> String {
    format!("drawing_check:{}", c.serial)
}

/// The ribbon's click: check the drawing `app.run` would have checked, and say what was found on
/// the status line.
pub(crate) fn start(app: &mut SolveApp) {
    if let Err(why) = crate::workspace::command_receiver(app, CHECK, &json!({})) {
        app.set_status(why, true);
        return;
    }
    request(app);
}

/// Check the open drawing. A check of the drawing as it is now that is already asked for is left to
/// finish.
fn request(app: &mut SolveApp) {
    let asked = Asked::of(app);
    if app.drawing_check.as_ref().is_some_and(|c| c.asked == asked) {
        return;
    }
    cancel(app);
    let check = Checking { worker: None, serial: crate::operations::serial(), started: crate::now_ms(), asked };
    if dropped_worker_runs(app) {
        app.drawing_check = Some(check);
    } else {
        launch(app, check);
    }
}

/// Whether a dropped check's worker is still running; its copy is let go once it answers.
fn dropped_worker_runs(app: &mut SolveApp) -> bool {
    let runs = app.drawing_check_dropped.as_ref().is_some_and(|done| matches!(done.try_recv(), Err(TryRecvError::Empty)));
    if !runs {
        app.drawing_check_dropped = None;
    }
    runs
}

/// Start `check`'s worker, or answer it at once.
fn launch(app: &mut SolveApp, mut check: Checking) {
    check.asked = Asked::of(app);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(wait) = app.apply_off_thread
        && !waits_for_the_window(app)
    {
        let mut copy = app.session.scratch_as_shown();
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = Arc::new(Progress::default());
        let watching = progress.clone();
        let language = app.preferences.language.clone();
        let spawned = std::thread::Builder::new().name("drawing check".into()).spawn(move || {
            let _language = solidcraft_ui_text::scope(&language);
            let reply = solidcraft_engine::doc::progress::watch(watching, || copy.execute(CHECK, &json!({})).map_err(|e| e.to_string()));
            let _ = tx.send((copy, reply));
        });
        if spawned.is_ok() {
            match crate::deferred::reply_within(&rx, wait) {
                Some(checked) => {
                    ended(app, &key(&check), outcome(&checked));
                    finish(app, check.asked, checked);
                }
                None => {
                    check.worker = Some(Worker { done: rx, progress });
                    app.drawing_check = Some(check);
                }
            }
            return;
        }
    }
    // Without a worker, and while the window holds commands back, as any command runs.
    let reply = app.run(CHECK, json!({}));
    say(app, reply);
}

fn outcome((_, reply): &Checked) -> Outcome {
    reply.as_ref().map_or_else(|why| Outcome::Failed(why.clone()), |_| Outcome::Done)
}

/// Whether `app.run` would refuse the check or keep it for later, which it then says itself.
#[cfg(not(target_arch = "wasm32"))]
fn waits_for_the_window(app: &SolveApp) -> bool {
    app.session.provisional
        || app.session.forms_prototype.is_some()
        || app.file_load_holds()
        || app.file_picker.is_some()
        || app.saving.is_some()
        || crate::edit_in_place::saving_finish_host(app)
}

fn finish(app: &mut SolveApp, asked: Asked, (copy, reply): Checked) {
    app.session.take_drawing_read(copy);
    if Asked::of(app) == asked {
        say(app, reply);
    } else {
        request(app);
    }
}

fn say(app: &mut SolveApp, reply: Result<Value, String>) {
    app.drawing_workspace.override_review = None;
    match reply {
        Err(why) => app.set_status(why, true),
        Ok(answer) => {
            let text = match answer["findings"].as_array().map_or(0, Vec::len) {
                0 => tr!(app, "ui.drawing_ribbon.check_clean").to_string(),
                n => tr!(app, "ui.drawing_ribbon.check_found", count = &n.to_string()),
            };
            app.set_status(text, false);
            if let Some(rows) = answer["dimension_overrides"].as_array().filter(|rows| !rows.is_empty()) {
                let asked = Asked::of(app);
                let rows = rows.iter().filter_map(|row| Comparison::from_reply(app, row)).collect();
                app.drawing_workspace.override_review = Some(Review { asked, rows });
            }
        }
    }
}

/// Only the ribbon's completed check opens this review. A script gets the same data in its reply.
pub(crate) struct Review {
    asked: Asked,
    rows: Vec<Comparison>,
}

struct Comparison {
    id: String,
    label: String,
    comparison: String,
    detail: String,
    enabled: bool,
    selected: bool,
}

impl Comparison {
    fn from_reply(app: &SolveApp, row: &Value) -> Option<Self> {
        let id = row["dimension"].as_str()?;
        let sheet = row["sheet"].as_str()?;
        let name = solidcraft_engine::doc::ids::decode(sheet)
            .and_then(|id| app.session.drawing(CHECK).ok()?.sheets.iter().find(|s| s.id == id))
            .map_or(sheet, |s| s.name.as_str());
        let label = tr!(app, "ui.drawing_check.dimension", sheet = name, id = id);
        let typed = row["typed_text"].as_str()?;
        let measured = row["measured_text"].as_str().unwrap_or("—");
        let comparison = tr!(app, "ui.drawing_check.compare", typed = typed, measured = measured);
        let replacement = row["replacement"].as_str();
        let detail = match replacement {
            Some(template) => tr!(app, "ui.drawing_check.replace", template = template),
            None => crate::i18n::tr_diagnostic(row["why"].as_str()?),
        };
        Some(Self { id: id.to_string(), label, comparison, detail, enabled: replacement.is_some(), selected: false })
    }
}

/// Discard a stale selection on a drawing switch, edit, undo or deferred update. Even when these
/// still match, the command reads every selected dimension again before making one drawing edit.
pub(crate) fn show_overrides(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut review) = app.drawing_workspace.override_review.take() else { return };
    if !crate::drawing_workspace::active(app) || review.asked != Asked::of(app) {
        return;
    }
    let ready = review.rows.iter().any(|row| row.selected);
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("drawing_dimension_overrides"), "dimension", tr!(app, "ui.drawing_check.overrides"))
        .fields()
        .wrap_actions()
        .actions(tr!(app, "cmd.drawing_dimension_restore"), tr!(app, "ui.cancel"), None)
        .show(ctx, ready, |ui| {
            for row in &mut review.rows {
                ui.push_id(&row.id, |ui| {
                    let choice = ui.add_enabled_ui(row.enabled, |ui| ui_kit::checkbox(ui, &row.label, &mut row.selected)).inner;
                    crate::scenario::publish_handle(&format!("drawing:restore:{}", row.id), choice.rect.center());
                    ui.label(&row.comparison);
                    ui.label(&row.detail);
                    ui.separator();
                });
            }
        });
    if closed || action == ui_kit::Action::Cancel {
        return;
    }
    if ready && action == ui_kit::Action::Ok {
        let dimensions: Vec<_> = review.rows.iter().filter(|row| row.selected).map(|row| &row.id).collect();
        match app.run("drawing.dimension.restore", json!({"dimensions": dimensions})) {
            Ok(reply) => {
                let count = reply["restored"].as_array().map_or(0, Vec::len);
                for skipped in reply["skipped"].as_array().into_iter().flatten() {
                    if let (Some(id), Some(why)) = (skipped["dimension"].as_str(), skipped["why"].as_str()) {
                        app.messages.push(&format!("{id} · {}", crate::i18n::tr_diagnostic(why)), false, crate::now_ms());
                    }
                }
                app.set_status(tr!(app, "ui.drawing_check.restored", count = &count.to_string()), false);
                return;
            }
            Err(why) => app.set_status(why, true),
        }
    }
    app.drawing_workspace.override_review = Some(review);
}

/// Each frame: say a finished check's answer, start a queued one, or drop a check whose drawing is
/// no longer shown.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let dropped = dropped_worker_runs(app);
    if dropped {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let Some(check) = &app.drawing_check else { return };
    if check.asked.session != app.session.uid || check.asked.drawing != app.session.open_drawing {
        cancel(app);
        return;
    }
    let Some(worker) = &check.worker else {
        if !dropped && let Some(queued) = app.drawing_check.take() {
            launch(app, queued);
            ctx.request_repaint();
        }
        return;
    };
    let checked = match worker.done.try_recv() {
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        Err(TryRecvError::Disconnected) => None,
        Ok(checked) => Some(checked),
    };
    let Some(check) = app.drawing_check.take() else { return };
    match checked {
        None => {
            let why = tr!(app, "ui.drawing_check.stopped").to_string();
            ended(app, &key(&check), Outcome::Failed(why.clone()));
            app.set_status(why, true);
        }
        Some(checked) => {
            ended(app, &key(&check), outcome(&checked));
            finish(app, check.asked, checked);
        }
    }
    ctx.request_repaint();
}

/// Drop the check asked for: nothing it finds is used. A worker already running cannot be stopped
/// part way through its views; it runs to its end, and the next check waits for it. `false` when
/// none was asked for.
pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let Some(check) = app.drawing_check.take() else { return false };
    ended(app, &key(&check), Outcome::Cancelled);
    if let Some(worker) = check.worker {
        worker.progress.cancel();
        app.drawing_check_dropped = Some(worker.done);
    }
    true
}

/// A check of the drawing shown whose worker answers only when the test says: through the sender,
/// or by dropping it.
#[cfg(test)]
pub(crate) fn held(app: &mut SolveApp) -> std::sync::mpsc::Sender<Checked> {
    let (tx, done) = std::sync::mpsc::channel();
    let worker = Some(Worker { done, progress: Default::default() });
    app.drawing_check = Some(Checking { worker, serial: crate::operations::serial(), started: crate::now_ms(), asked: Asked::of(app) });
    tx
}
