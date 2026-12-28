//! Commands that recompute the history, computed off the window thread as OK is (#1201): the
//! history marker dragged or clicked, a feature suppressed, reordered or deleted from the
//! timeline, undo and redo, the marker put back after a sketch. On a part with a slow feature
//! after the marker (a line of text cut into a block), each of these ran that feature's boolean
//! on the window thread, and the window froze until it was done.
//!
//! The command is evaluated on a copy of the session ([`solidcraft_engine::Session::ahead`]),
//! which leaves what it computes in the evaluation cache the session shares. Done within the
//! app's wait ([`crate::dialogs::APPLY_AT_ONCE`]), the command just runs; otherwise the window
//! goes on, saying it computes, and the command runs for real once the evaluation is in, taking
//! the features it evaluated ([`solidcraft_engine::Session::prime`]) rather than computing them
//! again. Commands asked for meanwhile wait their turn; a marker moved again
//! replaces the move still waiting, so a drag computes where it ends rather than every slot it
//! crossed. A parameter changed in the Parameters dialog and a configuration activated in the
//! configurations table compute the same way (#6777), and so does a dimension's value typed in
//! its box, which waits closed for the outcome (#29138).
//!
//! A delete first checks what it takes with it and what it would make fail (#2678): the
//! timeline's Delete asks `timeline.dependents`, Delete on the selection runs `selection.delete`
//! as a dry run. Each check evaluates the history after the deleted feature, so it is computed
//! the same way ([`DeleteCheck`]): the window goes on while it computes, then the delete runs, or
//! the confirmation opens, with the check's results already in the cache.

use serde_json::Value;

use crate::SolveApp;

/// The web app's worker that evaluates history commands ahead of the page
/// ([`solidcraft_engine::browser_ahead`]): the browser's stand-in for the desktop's thread.
#[cfg(target_arch = "wasm32")]
pub trait BrowserAheadHost {
    /// Send a [`solidcraft_engine::browser_ahead::request`]; what the worker evaluated arrives on
    /// `done` (`None` when it could not answer: the page then evaluates the command itself).
    /// False when it could not be sent.
    fn submit_ahead(&self, request: Vec<u8>, done: std::sync::mpsc::Sender<Option<solidcraft_engine::Evaluated>>) -> bool;
}

/// A command computing off the window thread.
pub struct Deferred {
    done: std::sync::mpsc::Receiver<Option<solidcraft_engine::Evaluated>>,
    /// What it evaluated, once in (`Some(None)`: it failed, or its thread is gone).
    evaluated: Option<Option<solidcraft_engine::Evaluated>>,
    /// When it started (ms).
    pub(crate) started: f64,
    pub(crate) command: (String, Value),
    /// The design's revision it was computed for: a design changed meanwhile computes it again.
    revision: u64,
    /// How far its evaluation is, and its Cancel ([`crate::operations`]).
    pub(crate) progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    /// Which operation it is ([`crate::operations::serial`]), the same while it waits its turn,
    /// computes and computes again.
    pub(crate) serial: u64,
    /// Every result the evaluation ahead computed, whatever the evaluation cache dropped since,
    /// for the run here (a parameter change evaluates twice: the first evaluation is not the
    /// one `evaluated` holds).
    kept: Option<std::sync::Arc<solidcraft_engine::doc::KeptResults>>,
}

impl Deferred {
    /// Tests: `command` computing until the returned sender goes.
    #[cfg(test)]
    pub(crate) fn held(command: &str) -> (Deferred, std::sync::mpsc::Sender<Option<solidcraft_engine::Evaluated>>) {
        let (tx, done) = std::sync::mpsc::channel();
        let job = Deferred {
            done,
            evaluated: None,
            started: crate::now_ms(),
            command: (command.to_string(), Value::Object(Default::default())),
            revision: 0,
            progress: Default::default(),
            serial: crate::operations::serial(),
            kept: None,
        };
        (job, tx)
    }

    pub(crate) fn finished(&mut self) -> bool {
        if self.evaluated.is_none() {
            match self.done.try_recv() {
                Ok(evaluated) => self.evaluated = Some(evaluated),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.evaluated = Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        self.evaluated.is_some()
    }
}

#[cfg(test)]
impl Deferred {
    /// A command that never finishes computing, with the sender that keeps it so, for the tests
    /// of what waits for one (the real worker would finish in a moment).
    pub(crate) fn never_done(id: &str, params: Value, revision: u64) -> (Self, std::sync::mpsc::Sender<Option<solidcraft_engine::Evaluated>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let job = Deferred {
            done: rx,
            evaluated: None,
            started: crate::now_ms(),
            command: (id.to_string(), params),
            revision,
            progress: Default::default(),
            serial: crate::operations::serial(),
            kept: None,
        };
        (job, tx)
    }
}

/// Per-tab agent chat control requests and off-thread jobs (used when `agent_shared_session` is
/// off). Moves with the design's [`DocJobs`] on tab switch so background tabs keep executing tool
/// calls against their own session without touching the foreground tab.
#[derive(Default)]
pub(crate) struct ChatJobs {
    pub(crate) held: std::collections::VecDeque<crate::control::ControlRequest>,
    pub(crate) job: Option<crate::control_job::ControlJob>,
    pub(crate) answering: Vec<crate::control_job::ControlJob>,
    /// On a tab in the background, the first held request waits for the SMLib checks its design
    /// left running ([`crate::control_job::background_checks_hold`]).
    pub(crate) checks_waiting: bool,
}

impl ChatJobs {
    /// Whether this tab has any queued or in-flight control work (agent chat or background MCP).
    pub(crate) fn is_busy(&self) -> bool {
        self.job.is_some() || !self.answering.is_empty() || !self.held.is_empty()
    }

    /// Whether this tab has any queued or in-flight agent chat tool work (excluding external MCP).
    pub(crate) fn has_chat_work(&self) -> bool {
        self.job.as_ref().is_some_and(crate::control_job::ControlJob::is_chat)
            || self.answering.iter().any(crate::control_job::ControlJob::is_chat)
            || self.held.iter().any(|r| r.chat_turn.is_some())
    }

    /// The agent chat call still on this tab, as a refusal names it: the running one's label, else
    /// the command (or method) of the first one waiting. `None` exactly when [`Self::has_chat_work`] is false.
    pub(crate) fn chat_work_label(&self) -> Option<String> {
        let running = self.job.iter().chain(&self.answering).find(|job| job.is_chat()).map(|job| job.label.clone());
        running.or_else(|| {
            self.held.iter().find(|r| r.chat_turn.is_some()).map(|r| {
                let command = r.params.get("command").or_else(|| r.params.get("id")).and_then(Value::as_str);
                command.unwrap_or(&r.method).to_string()
            })
        })
    }

    /// Cancel and refuse queued or in-flight agent chat requests (`chat_turn.is_some()`), leaving
    /// external MCP requests on this tab untouched.
    pub(crate) fn cancel_chat(&mut self) {
        let mut kept = std::collections::VecDeque::new();
        while let Some(req) = self.held.pop_front() {
            if req.chat_turn.is_some() {
                req.ticket.cancel();
                let _ = req.reply.send(crate::control::cancelled_chat_response());
            } else {
                kept.push_back(req);
            }
        }
        self.held = kept;
        if self.job.as_ref().is_some_and(crate::control_job::ControlJob::is_chat)
            && let Some(job) = self.job.take()
        {
            job.cancel_for_close();
        }
        let mut i = 0;
        while i < self.answering.len() {
            if self.answering[i].is_chat() {
                self.answering.remove(i).cancel_for_close();
            } else {
                i += 1;
            }
        }
    }

    /// Cancel and refuse every queued or in-flight request (when the tab closes or is replaced).
    pub(crate) fn cancel_all(&mut self) {
        for req in self.held.drain(..) {
            req.ticket.cancel();
            let reply = if req.chat_turn.is_some() {
                crate::control::cancelled_chat_response()
            } else {
                serde_json::json!({"ok": false, "error": "the design tab was closed"})
            };
            let _ = req.reply.send(reply);
        }
        if let Some(job) = self.job.take() {
            job.cancel_for_close();
        }
        for job in self.answering.drain(..) {
            job.cancel_for_close();
        }
    }
}

/// What one design has computing off the window thread or waiting its turn. It belongs to that
/// design: it waits with its tab while another is shown, holds up nothing there, and goes when
/// the design closes (the worker runs on to its end and its result is dropped).
#[derive(Default)]
pub struct DocJobs {
    deferred: Option<Deferred>,
    queue: Vec<(String, Value, u64)>,
    /// What waits in `queue` for a weld's bead, or behind that ([`crate::weld_wait`]).
    pub(crate) weld_wait: Option<f64>,
    weld_undone: Vec<crate::weld_wait::Undone>,
    weld_ahead: crate::weld_drag::Ahead,
    start_after_roll: Option<(String, Option<u64>)>,
    delete_check: Option<DeleteCheck>,
    dim_waiting: Vec<crate::dim_view::Waiting>,
    pub(crate) chat_jobs: ChatJobs,
}

impl DocJobs {
    /// Whether this tab has no queued or in-flight background work.
    pub(crate) fn is_idle(&self) -> bool {
        self.deferred.is_none()
            && self.queue.is_empty()
            && self.start_after_roll.is_none()
            && self.delete_check.is_none()
            && !self.chat_jobs.is_busy()
            && !self.chat_jobs.has_chat_work()
    }

    /// Whether a command, or a save, computes or stands in the queue.
    pub(crate) fn pending(&self) -> bool {
        self.weld_wait.is_some() || self.deferred.is_some() || !self.queue.is_empty()
    }

    /// Whether the first of these can go on now, on `session`, their design: its computation is in, or no weld's bead
    /// it needs is still being built (started here where none is).
    pub(crate) fn can_go_on(&mut self, session: &solidcraft_engine::Session) -> bool {
        if let Some(job) = &mut self.deferred {
            return job.finished();
        }
        let needs = |id: &str| !crate::weld_wait::is_save(id) && crate::weld_wait::needs_beads_in(session, &self.weld_ahead, id);
        self.weld_wait.is_none() || self.queue.first().is_none_or(|(id, ..)| !needs(id))
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.deferred.is_some() || !self.queue.is_empty() || self.delete_check.is_some()
    }
}

/// How a command asked to run off the window thread goes.
enum Start {
    /// It computes off the window thread (in the browser, in the web app's worker).
    Later(Deferred),
    /// It runs now, with what was evaluated for it ahead (if anything).
    Now(Option<solidcraft_engine::Evaluated>, Option<std::sync::Arc<solidcraft_engine::doc::KeptResults>>),
}

/// A delete's check computing off the window thread: each check command's reply, in order.
pub struct DeleteCheck {
    done: std::sync::mpsc::Receiver<Vec<Result<Value, String>>>,
    /// When it started (ms).
    pub(crate) started: f64,
    then: AfterCheck,
    /// What the check computes, for the delete itself to find instead of building it again on
    /// the window thread (#9917).
    kept: std::sync::Arc<solidcraft_engine::doc::KeptResults>,
    /// The design's revision it was computed for: a design changed meanwhile checks again.
    revision: u64,
    /// How far its evaluation is, and its Cancel ([`crate::operations`]).
    pub(crate) progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
}

/// A computation dropped unfinished (cancelled, or its result no longer wanted) stops at its
/// next feature rather than running on unseen.
impl Drop for Deferred {
    fn drop(&mut self) {
        if self.evaluated.is_none() {
            self.progress.cancel();
        }
    }
}

/// What a delete does once its check is in.
#[derive(Clone, Debug)]
pub(crate) enum AfterCheck {
    /// The timeline's Delete of these features (a `timeline.dependents` report for each), and
    /// of the timeline folders that go with them.
    Timeline { features: Vec<u64>, groups: Vec<solidcraft_engine::doc::ids::ObjectId> },
    /// Delete with these `selection.delete` parameters (the report of its dry run).
    Selection(Value),
}

impl AfterCheck {
    /// Check again, for the design as it is now.
    fn restart(self, app: &mut SolveApp) {
        match self {
            AfterCheck::Timeline { features, groups } => {
                let ids: Vec<u64> = features.into_iter().filter(|id| app.session.doc.feature(*id).is_some()).collect();
                let groups: Vec<_> = groups.into_iter().filter(|id| app.session.doc.timeline_groups.iter().any(|g| g.id == *id)).collect();
                if !groups.is_empty() {
                    crate::timeline::delete_folders(app, groups, ids);
                } else if !ids.is_empty() {
                    crate::timeline::delete_features(app, ids);
                }
            }
            AfterCheck::Selection(params) => crate::delete::request(app, params),
        }
    }

    /// Carry on with the check's replies, and what it `kept` (when it ran ahead) for the delete.
    fn finish(self, app: &mut SolveApp, replies: Vec<Result<Value, String>>, kept: Option<std::sync::Arc<solidcraft_engine::doc::KeptResults>>) {
        match self {
            AfterCheck::Timeline { features, groups } => {
                let reports: Vec<Value> = replies.into_iter().map(Result::unwrap_or_default).collect();
                crate::timeline::delete_checked_features(app, features, groups, &reports);
            }
            AfterCheck::Selection(params) => {
                let report = replies.into_iter().next().unwrap_or_else(|| Err("the delete was not checked".into()));
                crate::delete::checked(app, params, report, kept);
            }
        }
    }
}

/// The reply a worker sends on `done`, when it comes within `wait`. As with the history's
/// commands, a wait of zero always leaves the reply for a later frame, and then `done` is not
/// read at all: a reply that is already in stays in it for that frame. (Read here and not used,
/// it left the frame nothing to receive but the worker's end, and the delete it was for was
/// dropped as one that could not be checked.)
pub(crate) fn reply_within<T>(done: &std::sync::mpsc::Receiver<T>, wait: std::time::Duration) -> Option<T> {
    if wait.is_zero() {
        return None;
    }
    done.recv_timeout(wait).ok()
}

/// Commands a later one of the same kind replaces while they wait: where the marker ends is all
/// that counts.
pub(crate) fn replaced_by_a_later_one(id: &str) -> bool {
    id == "timeline.roll_to"
}

impl SolveApp {
    /// Swap the active design's [`DocJobs`] for `incoming`, the jobs of the design taking its
    /// place, and hand back the outgoing ones.
    pub(crate) fn swap_jobs(&mut self, incoming: DocJobs) -> DocJobs {
        DocJobs {
            deferred: std::mem::replace(&mut self.deferred, incoming.deferred),
            queue: std::mem::replace(&mut self.deferred_queue, incoming.queue),
            weld_wait: std::mem::replace(&mut self.weld_wait, incoming.weld_wait),
            weld_undone: std::mem::replace(&mut self.weld_undone, incoming.weld_undone),
            weld_ahead: std::mem::replace(&mut self.weld_ahead, incoming.weld_ahead),
            start_after_roll: std::mem::replace(&mut self.start_after_roll, incoming.start_after_roll),
            delete_check: std::mem::replace(&mut self.delete_check, incoming.delete_check),
            dim_waiting: std::mem::replace(&mut self.dim_waiting, incoming.dim_waiting),
            chat_jobs: std::mem::replace(&mut self.chat_jobs, incoming.chat_jobs),
        }
    }

    /// The active design's revision moved from `before` to `after` only to refresh the views
    /// (a tab shown again): its jobs were not computed for an older design.
    pub(crate) fn jobs_view_changed(&mut self, before: u64, after: u64) {
        if let Some(job) = &mut self.deferred
            && job.revision == before
        {
            job.revision = after;
        }
        if let Some(check) = &mut self.delete_check
            && check.revision == before
        {
            check.revision = after;
        }
        if let Some(job) = &mut self.chat_jobs.job {
            job.view_changed(before, after);
        }
    }

    /// A direct exit or editor switch supersedes any queued sketch exit. A late worker must
    /// never finish a different sketch that was opened while it computed.
    pub(crate) fn take_sketch_exit(&mut self) -> Option<String> {
        let is_exit = |id: &str| matches!(id, "sketch.finish" | "sketch.cancel");
        let pending = self.deferred.as_ref().filter(|job| is_exit(&job.command.0)).map(|job| job.command.0.clone());
        if pending.is_some() {
            self.deferred = None;
        }
        let queued = self.deferred_queue.iter().find(|(id, _, _)| is_exit(id)).map(|(id, _, _)| id.clone());
        self.deferred_queue.retain(|(id, _, _)| !is_exit(id));
        pending.or(queued)
    }

    /// Run a command that may recompute much of the history, off the window thread when it takes
    /// a while (see the module notes). `Ok(Null)` when it is left computing or waiting its turn:
    /// its outcome then shows as any command's does (an error in the status line).
    pub fn run_heavy(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.run_heavy_as(id, params, crate::operations::serial())
    }

    /// [`Self::run_heavy`], as the operation `serial` (the operations panel's row).
    pub(crate) fn run_heavy_as(&mut self, id: &str, params: Value, serial: u64) -> Result<Value, String> {
        if id == "edit.redo"
            && let Some(again) = crate::weld_wait::redo(self)
        {
            return again;
        }
        // (a new edit ends what could be redone, also where it is computed beside the window or waits)
        if !self.runs_now && solidcraft_engine::find_command(id).is_some_and(|spec| spec.undoable) {
            self.weld_undone.clear();
        }
        if crate::weld_wait::behind(self, id, &params, serial) {
            return Ok(Value::Null);
        }
        crate::sketch_view::sync(self)?;
        crate::workspace::command_receiver(self, id, &params)?;
        if id == "timeline.play" {
            return self.run(id, params);
        }
        if matches!(id, "edit.undo" | "edit.redo" | "timeline.roll_to") {
            self.close_editor_for_history()?;
        }
        // A manual history action takes over from playback. Playback takes its state out
        // while submitting its own next step, then puts it back to wait for that step.
        crate::timeline::stop_playback(self);
        if self.deferred.is_some() {
            // (before a save that waits: that goes last)
            crate::weld_wait::enqueue(self, id, params, serial);
            return Ok(Value::Null);
        }
        match self.begin_deferred(id, &params, serial) {
            Start::Later(job) => {
                self.deferred = Some(job);
                Ok(Value::Null)
            }
            Start::Now(evaluated, kept) => {
                let r = self.run_evaluated(id, params, evaluated.as_ref(), kept);
                // One that waited its turn (a row) and then ran at once ends here.
                let outcome = match &r {
                    Ok(_) => crate::operations::Outcome::Done,
                    Err(e) => crate::operations::Outcome::Failed(crate::friendly_error(id, e)),
                };
                crate::operations::ended(self, &format!("history:{serial}"), outcome);
                r
            }
        }
    }

    /// Whether the operation `serial` ([`Self::run_heavy_as`]) is computing off the window thread
    /// or waiting its turn.
    pub(crate) fn heavy_waiting(&self, serial: u64) -> bool {
        self.deferred.as_ref().is_some_and(|job| job.serial == serial) || self.deferred_queue.iter().any(|(_, _, s)| *s == serial)
    }

    /// Run a command for real, taking the features `evaluated` computed for it ahead, and any
    /// other result that evaluation `kept`, so the window thread computes none of them again.
    fn run_evaluated(
        &mut self,
        id: &str,
        params: Value,
        evaluated: Option<&solidcraft_engine::Evaluated>,
        kept: Option<std::sync::Arc<solidcraft_engine::doc::KeptResults>>,
    ) -> Result<Value, String> {
        if let Some(evaluated) = evaluated {
            self.session.prime(evaluated);
        }
        let r = self.run_with_kept(kept, |app| app.run(id, params));
        self.session.unprime();
        r
    }

    /// Since when a command, or a delete's check, has been computing off the window thread (ms),
    /// if one is.
    pub fn computing_since(&self) -> Option<f64> {
        let started = [
            self.deferred.as_ref().map(|d| d.started),
            self.weld_wait,
            self.delete_check.as_ref().map(|c| c.started),
            self.pending_feature_edit.as_ref().map(|edit| edit.started),
            self.sketch_refreshes.get(&self.session.uid).map(|job| job.started),
            self.start_after_roll.as_ref().and_then(|_| self.sketch_refreshes.values().map(|job| job.started).reduce(f64::min)),
        ];
        started.into_iter().flatten().reduce(f64::min)
    }

    /// Whether the "Computing" toast can stop what it waits for (#8266): a history command or a
    /// delete's check computing off the window thread. A feature edit applying has its own
    /// dialog, with its own Cancel.
    pub fn can_cancel_computing(&self) -> bool {
        self.deferred.is_some()
            || self.weld_wait.is_some()
            || self.delete_check.is_some()
            || self.start_after_roll.is_some()
            || self.sketch_refreshes.get(&self.session.uid).is_some_and(|job| !job.progress.is_cancelled())
    }

    /// Stop waiting for the history command, and the delete check, computing off the window thread
    /// (#8266), and drop the commands waiting behind them. The design is as it was before they
    /// started: a command only runs for real once its evaluation is in. The worker threads run
    /// to the end of what they evaluate and their results are dropped (the same as Cancel while a
    /// feature is applying).
    pub fn cancel_computing(&mut self) {
        crate::sketch_view::cancel_refresh(self);
        self.deferred = None;
        let save_waits = crate::weld_wait::save_waits(self);
        self.deferred_queue.clear();
        self.weld_wait = None;
        self.weld_undone.clear();
        self.save_all_waits = false;
        self.delete_check = None;
        if save_waits {
            crate::documents::save_dropped(self);
        }
        if let Some(d) = self.params.as_mut() {
            d.close_after_apply = false;
        }
    }

    /// Run a delete's check `commands` and carry on with `then` once their replies are in: off
    /// the window thread when it takes longer than the app's wait (see the module notes),
    /// otherwise right away. A Delete while another delete is being checked is left out.
    pub(crate) fn check_delete(&mut self, commands: Vec<(String, Value)>, then: AfterCheck) {
        if self.delete_check.is_some() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(wait) = self.apply_off_thread
            && !self.file_load_holds()
            && self.file_picker.is_none()
        {
            let ahead = self.session.ahead();
            let kept = ahead.kept();
            let (tx, rx) = std::sync::mpsc::channel();
            let checks = commands.clone();
            let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
            let watching = progress.clone();
            let spawned = std::thread::Builder::new().name("delete check".into()).spawn(move || {
                let replies = solidcraft_engine::doc::progress::watch(watching, || ahead.replies(&checks));
                let _ = tx.send(replies.into_iter().map(|r| r.map_err(|e| e.to_string())).collect());
            });
            if spawned.is_ok() {
                let check = DeleteCheck { done: rx, started: crate::now_ms(), then, revision: self.session.revision, kept, progress };
                match reply_within(&check.done, wait) {
                    Some(replies) => check.then.finish(self, replies, Some(check.kept.clone())),
                    None => self.delete_check = Some(check),
                }
                return;
            }
        }
        let replies = commands.iter().map(|(id, params)| self.session.execute(id, params).map_err(|e| e.to_string())).collect();
        then.finish(self, replies, None);
    }

    /// Each frame: a delete whose check is in carries on (checked again when the design changed
    /// meanwhile).
    pub(crate) fn poll_delete_check(&mut self, ctx: &egui::Context) {
        let Some(check) = &self.delete_check else { return };
        let replies = match check.done.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
            Ok(replies) => Some(replies),
        };
        let Some(check) = self.delete_check.take() else { return };
        let stands = |app: &SolveApp| (app.session.revision, app.deferred.is_some(), app.deferred_queue.len());
        let before = stands(self);
        use crate::operations::{Outcome, ended};
        match replies {
            None => {
                ended(self, "delete_check", Outcome::Failed("the delete could not be checked".into()));
                self.set_status("the delete could not be checked", true);
            }
            Some(_) if check.revision != self.session.revision => check.then.restart(self),
            Some(replies) => {
                ended(self, "delete_check", Outcome::Done);
                check.then.finish(self, replies, Some(check.kept));
            }
        }
        // (nothing deleted: it was refused, or a question about it is open. No save or close goes on without it)
        if self.delete_check.is_none() && stands(self) == before {
            crate::weld_wait::failed(self);
        }
    }

    /// Each frame: a command whose evaluation is in runs, then the next one waiting starts.
    pub(crate) fn poll_deferred(&mut self, ctx: &egui::Context) {
        let undone = crate::weld_wait::take_undone(self);
        self.at_once(|app| app.run_deferred(ctx));
        crate::weld_wait::put_undone(self, undone);
        crate::weld_wait::settle(self);
        crate::weld_drag::settle(self);
    }

    fn run_deferred(&mut self, ctx: &egui::Context) {
        crate::sketch_view::poll_refreshes(self, ctx);
        crate::dim_view::forget_dropped(self);
        if let Some(job) = &mut self.deferred {
            if !job.finished() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            if let Some(mut job) = self.deferred.take() {
                let (id, params) = std::mem::take(&mut job.command);
                let superseded = replaced_by_a_later_one(&id) && self.deferred_queue.first().is_some_and(|(q, _, _)| *q == id);
                let key = format!("history:{}", job.serial);
                if job.revision != self.session.revision {
                    // The design changed meanwhile: computed again for the design as it is now.
                    let r = self.run_heavy_as(&id, params, job.serial);
                    if r.is_err() {
                        crate::weld_wait::failed(self);
                    }
                    if !self.heavy_waiting(job.serial) {
                        crate::dim_view::heavy_finished(self, job.serial, &r);
                    }
                } else if !superseded {
                    // This is playback's own completed step, not a manual history edit.
                    let playback = self.timeline_playback.take();
                    let param_changes = (id == "parameters.change").then(|| params.clone());
                    let r = self.run_evaluated(&id, params, job.evaluated.take().flatten().as_ref(), job.kept.take());
                    self.timeline_playback = playback;
                    if let Some(params) = param_changes {
                        crate::params_dialog::deferred_change_finished(self, &params, r.as_ref().err().map(String::as_str));
                    }
                    crate::dim_view::heavy_finished(self, job.serial, &r);
                    if r.is_err() {
                        crate::weld_wait::failed(self);
                    }
                    if let Ok(out) = &r
                        && id == "body.remove_history"
                    {
                        crate::context_menu::remove_history_report(self, out);
                    }
                    let outcome = match r {
                        Ok(_) => crate::operations::Outcome::Done,
                        Err(e) => crate::operations::Outcome::Failed(crate::friendly_error(&id, &e)),
                    };
                    crate::operations::ended(self, &key, outcome);
                } else {
                    // A later one of the same kind does it (where the marker ends is all that counts).
                    crate::operations::ended(self, &key, crate::operations::Outcome::Done);
                }
            }
        }
        if self.deferred.is_none() && !self.deferred_queue.is_empty() && !crate::weld_wait::holds(self, ctx) {
            let (id, params, serial) = self.deferred_queue.remove(0);
            // (one a frame: the next one, or the end of what this one starts, comes with the next frame, moved mouse or not)
            ctx.request_repaint();
            if crate::weld_wait::saves(self, &id, &params) {
                return;
            }
            let param_changes = (id == "parameters.change").then(|| params.clone());
            let r = self.run_heavy_as(&id, params, serial);
            // (one that waited for a bead no longer fits the design: said even where it was refused before it ran)
            if let Err(e) = &r {
                if self.weld_wait.is_some() {
                    self.set_status(crate::friendly_error(&id, e), true);
                }
                crate::weld_wait::failed(self);
            }
            if let Some(params) = param_changes
                && self.deferred.is_none()
            {
                crate::params_dialog::deferred_change_finished(self, &params, r.as_ref().err().map(String::as_str));
            }
            if !self.heavy_waiting(serial) {
                crate::dim_view::heavy_finished(self, serial, &r);
            }
        }
        if self.deferred.is_none()
            && !self.session.needs_sketch_finish_evaluation()
            && self.deferred_queue.is_empty()
            && let Some((id, sketch)) = self.start_after_roll.take()
            && self.dialog.is_none()
            && self.tool.is_none()
            && self.prepared_edit_starts.get(&self.session.uid).is_some_and(|prepared| prepared == &id)
        {
            self.start_interactive(&id, sketch);
        }
    }

    /// Start evaluating a command ahead. `None` when it should just run: not asked for
    /// ([`SolveApp::apply_off_thread`]), a file operation in progress, no threads (the web), or
    /// done within the wait.
    #[cfg(not(target_arch = "wasm32"))]
    fn begin_deferred(&self, id: &str, params: &Value, serial: u64) -> Start {
        let Some(wait) = self.apply_off_thread else { return Start::Now(None, None) };
        if self.file_load_holds() || self.file_picker.is_some() {
            return Start::Now(None, None);
        }
        let ahead = self.session.ahead();
        let kept = ahead.kept();
        let command = (id.to_string(), params.clone());
        let commands = vec![command.clone()];
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watching = progress.clone();
        // Tests hold the result until let go (`apply_gate`), so a window thread held up under load
        // cannot find the work already in where the command should still be computing.
        #[cfg(test)]
        let gate = self.apply_gate.clone();
        let spawned = std::thread::Builder::new().name("history".into()).spawn(move || {
            let cancelled = watching.clone();
            let evaluated = solidcraft_engine::doc::progress::watch(watching, || ahead.evaluate(&commands).ok());
            #[cfg(test)]
            if let Some(gate) = gate
                && let Ok(gate) = gate.lock()
            {
                let _ = gate.recv();
            }
            // A cancelled evaluation skipped features: what it holds is not the design's.
            let _ = tx.send(evaluated.filter(|_| !cancelled.is_cancelled()));
        });
        if spawned.is_err() {
            return Start::Now(None, None);
        }
        // Zero explicitly requests off-thread application, even if a fast worker
        // finishes before this thread is scheduled again. Apply on the next frame.
        if !wait.is_zero() {
            match rx.recv_timeout(wait) {
                Ok(evaluated) => return Start::Now(evaluated, Some(kept)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Start::Now(None, Some(kept)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        Start::Later(Deferred {
            done: rx,
            evaluated: None,
            started: crate::now_ms(),
            command,
            revision: self.session.revision,
            progress,
            serial,
            kept: Some(kept),
        })
    }

    /// The browser has no threads: the web app's worker evaluates the command ahead instead
    /// ([`BrowserAheadHost`]), from the document as it is now, or, for undo and redo, the one
    /// their step goes back to (the worker keeps no undo history). The page draws meanwhile, then
    /// runs the command taking what came back. Without the worker, or when the request can't be
    /// made, it just runs.
    #[cfg(target_arch = "wasm32")]
    fn begin_deferred(&self, id: &str, params: &Value, serial: u64) -> Start {
        let Some(host) = self.browser_ahead.as_ref() else { return Start::Now(None, None) };
        if self.file_load_holds() || self.file_picker.is_some() {
            return Start::Now(None, None);
        }
        let command = (id.to_string(), params.clone());
        let (start, commands) = match id {
            "edit.undo" => (self.session.undo.last().map(|step| step.doc.clone()), Vec::new()),
            "edit.redo" => (self.session.redo.last().map(|step| step.doc.clone()), Vec::new()),
            _ => (Some(self.session.doc.clone()), vec![command.clone()]),
        };
        let Some(request) = start.and_then(|doc| solidcraft_engine::browser_ahead::request(&doc, &commands).ok()) else {
            return Start::Now(None, None);
        };
        let (tx, rx) = std::sync::mpsc::channel();
        if !host.submit_ahead(request, tx) {
            return Start::Now(None, None);
        }
        Start::Later(Deferred {
            done: rx,
            evaluated: None,
            started: crate::now_ms(),
            command,
            revision: self.session.revision,
            progress: Default::default(),
            serial,
            kept: None,
        })
    }
}
