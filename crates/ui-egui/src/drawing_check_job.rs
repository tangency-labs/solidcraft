//! The ribbon's Check Drawing beside the window (#33686): a check draws every view not drawn yet,
//! seconds on a large drawing, so it runs on a copy of the session that shows the drawing as the
//! window does, and the window then keeps the views the copy drew
//! ([`solidcraft_engine::Session::take_drawing_read`]), so the next check draws only what changed.
//! One quicker than the app's wait answers at once; a longer one is a row of the operations panel,
//! whose X drops it. A drawing changed meanwhile is checked again; another design tab, another
//! drawing or none drops the check. Agents' and scripts' `drawing.check` does not come here.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::progress::Progress;

use crate::SolveApp;
use crate::operations::{Outcome, ended};

const CHECK: &str = "drawing.check";

/// The copy the check ran on, and its reply.
type Checked = (Session, Result<Value, String>);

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

/// A Check Drawing running on a worker.
pub(crate) struct Checking {
    done: Receiver<Checked>,
    pub(crate) progress: Arc<Progress>,
    /// Names the operations-panel row.
    serial: u64,
    asked: Asked,
}

/// The operations-panel row's key for `c`.
pub(crate) fn key(c: &Checking) -> String {
    format!("drawing_check:{}", c.serial)
}

/// Check the open drawing and say what was found on the status line. A check of the drawing as it
/// is now that is already running is left to finish.
pub(crate) fn start(app: &mut SolveApp) {
    let asked = Asked::of(app);
    if app.drawing_check.as_ref().is_some_and(|c| c.asked == asked) {
        return;
    }
    cancel(app);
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
                Some(checked) => finish(app, asked, checked),
                None => app.drawing_check = Some(Checking { done: rx, progress, serial: crate::operations::serial(), asked }),
            }
            return;
        }
    }
    // Without a worker, and while the window holds commands back, as any command runs.
    let reply = app.run(CHECK, json!({}));
    say(app, reply);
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
        start(app);
    }
}

fn say(app: &mut SolveApp, reply: Result<Value, String>) {
    match reply {
        Err(why) => app.set_status(why, true),
        Ok(answer) => {
            let text = match answer["findings"].as_array().map_or(0, Vec::len) {
                0 => app.tr("ui.drawing_ribbon.check_clean").to_string(),
                n => app.tr("ui.drawing_ribbon.check_found").replace("{count}", &n.to_string()),
            };
            app.set_status(text, false);
        }
    }
}

/// Each frame: say a finished check's answer, or drop a check whose drawing is no longer shown.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(check) = &app.drawing_check else { return };
    if check.asked.session != app.session.uid || check.asked.drawing != app.session.open_drawing {
        cancel(app);
        return;
    }
    let checked = match check.done.try_recv() {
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
            let why = "the drawing could not be checked";
            ended(app, &key(&check), Outcome::Failed(why.into()));
            app.set_status(why, true);
        }
        Some(checked) => {
            let outcome = checked.1.as_ref().map_or_else(|why| Outcome::Failed(why.clone()), |_| Outcome::Done);
            ended(app, &key(&check), outcome);
            finish(app, check.asked, checked);
        }
    }
    ctx.request_repaint();
}

/// Drop a running check: it stops at its next check and nothing it finds is used. `false` when
/// none is running.
pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let Some(check) = app.drawing_check.take() else { return false };
    check.progress.cancel();
    ended(app, &key(&check), Outcome::Cancelled);
    true
}
