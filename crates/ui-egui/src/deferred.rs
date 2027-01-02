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
//! its box, which waits closed for the outcome (#29138), a feature's value changed on the model
//! ([`crate::feature_dims`], #13480), and a part drag's release, whose last frame stays shown until
//! then ([`crate::joint_drag::Released`]).
//!
//! Break Link opens the linked file as a design of its own, which running it again here would
//! open and evaluate again on the window thread (#37964). Its worker hands back the finished
//! commands instead ([`computes_whole`]), and the window takes them as a dialog's OK does. So does
//! Auto Constrain, whose time goes into solving the sketch and not into features (#40053). A paste of
//! components or features does the same: its checks of the copy would run here again
//! ([`crate::paste_job`]).
//!
//! The marker moved, a feature suppressed and a parameter changed are taken finished as well, while
//! nothing else is open ([`SolveApp::takes_finished`], #46630). To run one again here computes no
//! feature, but it goes through the whole history to find that each result fits, which a large
//! design notices.
//!
//! A delete first checks what it takes with it and what it would make fail (#2678): the
//! timeline's Delete asks `timeline.dependents`, Delete on the selection runs `selection.delete`
//! as a dry run. Each check evaluates the history after the deleted feature, so it is computed
//! the same way ([`DeleteCheck`]): the window goes on while it computes, then the delete runs, or
//! the confirmation opens, with the check's results already in the cache.

use serde_json::Value;

use crate::SolveApp;

/// Sets a parameter or a feature's value.
const CHANGE: &str = "parameters.change";

/// The web app's worker that evaluates history commands ahead of the page
/// ([`solidcraft_engine::browser_ahead`]): the browser's stand-in for the desktop's thread.
#[cfg(target_arch = "wasm32")]
pub trait BrowserAheadHost {
    /// Send a [`solidcraft_engine::browser_ahead::request`]; what the worker evaluated arrives on
    /// `done` (`None` when it could not answer: the page then evaluates the command itself).
    /// False when it could not be sent.
    fn submit_ahead(&self, request: Vec<u8>, done: std::sync::mpsc::Sender<Option<solidcraft_engine::Evaluated>>) -> bool;

    /// Return the comparison itself. Dropping its panel cancels this job alone.
    fn submit_pick(
        &self,
        request: Vec<u8>,
        done: std::sync::mpsc::Sender<solidcraft_engine::browser_ahead::PickAnswer>,
        progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    ) -> bool;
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
    /// The finished command, for one its worker computes whole ([`computes_whole`]): in before
    /// `done` says so.
    whole: Option<std::sync::mpsc::Receiver<Whole>>,
    /// The window to wake once that is in, given by the first frame that finds it computing.
    wake: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
    /// The copies of a paste its worker goes on with ([`crate::paste_job::ahead`]): they stay in the
    /// queue until they land with it.
    pub(crate) ahead: Vec<u64>,
    /// How many of [`Self::ahead`] the worker has computed: it stops after a while, and the rest wait on.
    pub(crate) computed: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Deferred {
    /// The copies computed with this one, once it is in: another that waits may be cancelled without
    /// this one being computed again (#42177 review). Pinned by
    /// `only_the_copies_computed_with_a_paste_must_wait_still`.
    pub(crate) fn computed_ahead(&self) -> &[u64] {
        self.ahead.get(..self.computed.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(&self.ahead)
    }
}

/// A marker moved whose worker went away without a result is moved here (#46630).
#[test]
fn a_marker_whose_worker_is_gone_is_moved_here() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for name in ["A", "B"] {
        h.app.run("solid.box", serde_json::json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": name})).unwrap();
    }
    let (mut job, done) = Deferred::never_done("timeline.roll_to", serde_json::json!({"position": 1}), h.app.session.revision);
    job.whole = Some(std::sync::mpsc::channel().1);
    h.app.deferred = Some(job);
    drop(done);
    h.frames(3);
    assert!(h.app.deferred.is_none());
    assert_eq!(h.app.session.doc.marker, Some(1));
}

/// Of three copies that wait behind a paste the worker computed one with it: a cancel of the last
/// leaves what is computed as it is, and a cancel of the first does not (#42177 review).
#[cfg(test)]
#[test]
fn only_the_copies_computed_with_a_paste_must_wait_still() {
    let (mut job, _held) = Deferred::held("component.paste_new");
    job.ahead = vec![1, 2, 3];
    assert!(job.computed_ahead().is_empty());
    job.computed.store(1, std::sync::atomic::Ordering::Relaxed);
    let mut app = SolveApp::new(Default::default(), Default::default());
    let wait = |app: &mut SolveApp, serials: &[u64]| {
        app.deferred_queue = serials.iter().map(|serial| ("component.paste_new".into(), Value::Null, *serial)).collect();
    };
    wait(&mut app, &[1, 2]);
    assert!(crate::paste_job::still_ahead(&app, job.computed_ahead()));
    wait(&mut app, &[2, 3]);
    assert!(!crate::paste_job::still_ahead(&app, job.computed_ahead()));
}

/// A command computed whole beside the window, or why it failed.
type Whole = Result<solidcraft_engine::ComputedCommands, String>;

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
            whole: None,
            wake: Default::default(),
            ahead: Vec::new(),
            computed: Default::default(),
        };
        (job, tx)
    }

    /// One computed whole wakes the window of `ctx` once it is in.
    fn wakes(&mut self, ctx: &egui::Context) {
        // It may have ended before it knew whom to wake.
        if self.whole.is_some() && self.wake.set(ctx.clone()).is_ok() && self.finished() {
            ctx.request_repaint();
        }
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
            whole: None,
            wake: Default::default(),
            ahead: Vec::new(),
            computed: Default::default(),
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
    redefine_after_finish: Option<(u64, u64, u64)>,
    /// What waits in `queue` for a weld's bead, or behind that ([`crate::weld_wait`]).
    pub(crate) weld_wait: Option<f64>,
    weld_undone: Vec<crate::weld_wait::Undone>,
    weld_ahead: crate::weld_drag::Ahead,
    start_after_roll: Option<(String, Option<u64>)>,
    delete_check: Option<DeleteCheck>,
    dim_waiting: Vec<crate::dim_view::Waiting>,
    breaking_links: Vec<crate::break_links::BreakLinks>,
    pastes: Vec<crate::paste_job::Paste>,
    released: Option<crate::joint_drag::Released>,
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

/// What is said of a computation whose worker ended without one.
const NO_RESULT: &str = "feature computation ended without a result";

/// How a command asked to run off the window thread goes.
enum Start {
    /// It computes off the window thread (in the browser, in the web app's worker).
    Later(Deferred),
    /// It runs now, with what was evaluated for it ahead (if anything).
    Now(Option<solidcraft_engine::Evaluated>, Option<std::sync::Arc<solidcraft_engine::doc::KeptResults>>),
    /// It was computed whole within the wait: it lands now.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Whole(Box<Whole>),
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

/// Commands whose worker hands back the finished result, taken as it is, rather than what it
/// evaluated for the command to run again here (see the module notes).
fn computes_whole(id: &str) -> bool {
    id == crate::break_links::COMMAND || crate::paste_job::runs(id) || auto_constrains(id)
}

/// The history's commands that the window can take finished too ([`SolveApp::takes_finished`]).
/// Undo and redo are none: the copy a worker computes on has no steps to go back to.
fn history_finishes(id: &str) -> bool {
    matches!(id, "timeline.roll_to" | "timeline.suppress" | CHANGE)
}

/// The Auto Constrain commands: their time goes into solving the sketch, which running them again
/// here would repeat on the window thread (#40053). They work on the sketch being edited.
pub(crate) fn auto_constrains(id: &str) -> bool {
    matches!(id, "sketch.auto_constrain" | "sketch.auto_constrain_from_datum" | "sketch.finish_auto_constrain")
}

impl DocJobs {
    /// Whether a part drag's release still computes for this design behind another tab.
    pub(crate) fn has_release(&self) -> bool {
        self.released.is_some()
    }

    #[cfg(test)]
    pub(crate) fn put_release(&mut self, released: Option<crate::joint_drag::Released>, job: Option<Deferred>) {
        self.released = released;
        self.deferred = job;
    }

    /// Take a part drag's release out of these jobs, its computation dropped.
    pub(crate) fn take_release(&mut self) -> Option<crate::joint_drag::Released> {
        let released = self.released.take()?;
        self.deferred.take_if(|job| released.is(job.serial));
        self.queue.retain(|(_, _, serial)| !released.is(*serial));
        Some(released)
    }
}

impl SolveApp {
    /// Swap the active design's [`DocJobs`] for `incoming`, the jobs of the design taking its
    /// place, and hand back the outgoing ones.
    pub(crate) fn swap_jobs(&mut self, incoming: DocJobs) -> DocJobs {
        DocJobs {
            deferred: std::mem::replace(&mut self.deferred, incoming.deferred),
            queue: std::mem::replace(&mut self.deferred_queue, incoming.queue),
            redefine_after_finish: std::mem::replace(&mut self.redefine_after_finish, incoming.redefine_after_finish),
            weld_wait: std::mem::replace(&mut self.weld_wait, incoming.weld_wait),
            weld_undone: std::mem::replace(&mut self.weld_undone, incoming.weld_undone),
            weld_ahead: std::mem::replace(&mut self.weld_ahead, incoming.weld_ahead),
            start_after_roll: std::mem::replace(&mut self.start_after_roll, incoming.start_after_roll),
            delete_check: std::mem::replace(&mut self.delete_check, incoming.delete_check),
            dim_waiting: std::mem::replace(&mut self.dim_waiting, incoming.dim_waiting),
            breaking_links: std::mem::replace(&mut self.breaking_links, incoming.breaking_links),
            pastes: std::mem::replace(&mut self.pastes, incoming.pastes),
            released: std::mem::replace(&mut self.released, incoming.released),
            chat_jobs: std::mem::replace(&mut self.chat_jobs, incoming.chat_jobs),
        }
    }

    /// [`DocJobs::take_release`] for the design shown.
    pub(crate) fn take_release(&mut self) -> Option<crate::joint_drag::Released> {
        crate::joint_drag::hide_released(self);
        let released = self.released.take()?;
        self.deferred.take_if(|job| released.is(job.serial));
        self.deferred_queue.retain(|(_, _, serial)| !released.is(*serial));
        Some(released)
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
        // An exit in progress has already left the queue. Drop the plane request
        // only when this call actually supersedes its pending Finish.
        if self.redefine_after_finish.is_some_and(|(serial, _, _)| self.heavy_waiting(serial)) {
            self.redefine_after_finish = None;
        }
        let pending = self.deferred.as_ref().filter(|job| is_exit(&job.command.0)).map(|job| job.command.0.clone());
        if pending.is_some() {
            self.deferred = None;
        }
        let queued = self.deferred_queue.iter().find(|(id, _, _)| is_exit(id)).map(|(id, _, _)| id.clone());
        self.deferred_queue.retain(|(id, _, _)| !is_exit(id));
        pending.or(queued)
    }

    /// Undo or Redo (`id`) from its keys or its button. While a command computes off the window
    /// thread it waits its turn, so it takes back that command and not the step before it.
    pub(crate) fn undo_or_redo(&mut self, id: &str) {
        // A drag on a drawing's sheet moves what it drags on release: going on after this, it would
        // move it then, and nothing this takes back could be redone.
        if crate::dim_view::preview().is_some() {
            crate::dim_view::drag_end();
        }
        drop(if self.deferred.is_some() { self.run_heavy(id, serde_json::json!({})) } else { self.run(id, serde_json::json!({})) });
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
        // One computed whole goes behind those asked for before it that still wait to land.
        // Auto Constrain goes past one that waits for the sketch to close.
        let behind = computes_whole(id)
            && self
                .deferred_queue
                .iter()
                .any(|(queued, _, asked)| computes_whole(queued) && *asked < serial && (self.whole_waits(id) || !self.whole_waits(queued)));
        if self.deferred.is_some() || behind {
            // (before a save that waits: that goes last)
            crate::weld_wait::enqueue(self, id, params, serial);
            return Ok(Value::Null);
        }
        // A paste pastes what was copied when it was asked for; what is copied by now stays copied.
        let copied = crate::paste_job::prepare(self, serial);
        let r = self.start_heavy(id, params, serial);
        if let Some(copied) = copied {
            self.session.replace_copied_features(copied);
        }
        r
    }

    /// Start a command whose turn it is: left computing (`Ok(Null)`), or run at once.
    fn start_heavy(&mut self, id: &str, params: Value, serial: u64) -> Result<Value, String> {
        let start = if computes_whole(id) { self.begin_whole(id, &params, serial)? } else { self.begin_deferred(id, &params, serial) };
        match start {
            Start::Later(job) => {
                self.deferred = Some(job);
                Ok(Value::Null)
            }
            start => {
                let r = match start {
                    Start::Whole(whole) => self.land_whole(id, &params, *whole),
                    Start::Now(evaluated, kept) => self.run_evaluated(id, params, evaluated.as_ref(), kept),
                    Start::Later(_) => Ok(Value::Null),
                };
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

    /// Whether the history's command `id` is computed whole now. While a sketch, a Form or a dialog is
    /// open, or a played motion study can still go back to the design it started from, it runs here as
    /// ever: those belong to this session, not to the copy it is computed on.
    /// So it does in the browser, whose worker hands back the features alone.
    #[cfg(not(target_arch = "wasm32"))]
    fn takes_finished(&self, id: &str) -> bool {
        let s = &self.session;
        history_finishes(id)
            && !self.file_operation_runs()
            && !s.provisional
            && s.active_sketch.is_none()
            && s.active_sheet_sketch.is_none()
            && s.forms_prototype.is_none()
            && !s.holds_study_start()
            && self.dialog.is_none()
            && self.applying.is_none()
            && self.pending_feature_edit.is_none()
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
        crate::joint_drag::hide_released(self);
        if let Some(evaluated) = evaluated {
            self.session.prime(evaluated);
        }
        let r = self.run_with_kept(kept, |app| app.run(id, params));
        self.session.unprime();
        r
    }

    /// Take a command computed whole ([`computes_whole`]), with everything that follows a
    /// command run here. Nothing is evaluated.
    fn land_whole(&mut self, id: &str, params: &Value, whole: Whole) -> Result<Value, String> {
        let revision = self.session.revision;
        let selected_before = self.session.selection.clone();
        let all_bodies = self.session.selection_all_bodies;
        let r = whole.and_then(|prepared| self.session.accept_commands(prepared).map_err(|e| e.to_string())).and_then(|replies| {
            let mut replies = replies.into_iter().map(|(_, reply)| reply);
            let first = replies.next().ok_or_else(|| NO_RESULT.to_string())?;
            // The copies computed with it ([`crate::paste_job::ahead`]) are the next in the queue.
            self.landed_with.extend(self.deferred_queue.drain(..replies.len()).zip(replies));
            Ok(first)
        });
        if crate::drawing_workspace::selection_is_drawings(self) {
            // The command selected in the model, and the picks here are those of a sheet that has the
            // focus by now. Pinned by `a_paste_that_ends_leaves_the_picks_of_a_focused_sheet`.
            self.session.selection.clone_from(&selected_before);
            self.session.selection_all_bodies = all_bodies;
        }
        self.after_command(id, params, revision, selected_before, r)
    }

    /// Each copy that landed with the one just finished is finished as if it had landed after it.
    fn finish_landed_with(&mut self) {
        for ((id, params, serial), reply) in std::mem::take(&mut self.landed_with) {
            let selected = self.session.selection.clone();
            let r = self.after_command(&id, &params, self.session.revision, selected, Ok(reply));
            crate::paste_job::finished(self, serial, &r);
            crate::operations::ended(self, &format!("history:{serial}"), crate::operations::Outcome::Done);
        }
    }

    /// A file being read, picked or written, during which no command runs ([`Self::run`]).
    pub(crate) fn file_operation_runs(&self) -> bool {
        self.file_load_holds() || self.file_picker.is_some() || self.saving.is_some() || crate::edit_in_place::saving_finish_host(self)
    }

    /// Whether `id`, a command computed whole, waits before it lands, or starts from the queue: a
    /// file operation runs, or the person is in a sketch or has just pressed a dialog's OK, which
    /// it would end or make fail. Auto Constrain works on that sketch and doesn't wait for it.
    fn whole_waits(&self, id: &str) -> bool {
        computes_whole(id)
            && (self.file_operation_runs()
                || (!auto_constrains(id) && (self.session.active_sketch.is_some() || self.session.active_sheet_sketch.is_some()))
                || self.applying.is_some()
                || self.pending_feature_edit.is_some())
    }

    /// Whether Auto Constrain computes, or waits its turn.
    pub(crate) fn auto_constraining(&self) -> bool {
        self.deferred.as_ref().is_some_and(|job| auto_constrains(&job.command.0)) || self.deferred_queue.iter().any(|(id, _, _)| auto_constrains(id))
    }

    /// Give up an Auto Constrain that computes or waits its turn: the sketch it is for closes.
    pub(crate) fn drop_auto_constrain(&mut self) {
        self.deferred.take_if(|job| auto_constrains(&job.command.0));
        self.deferred_queue.retain(|(id, _, _)| !auto_constrains(id));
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

    /// Since when the "Computing" toast has had work to show: [`SolveApp::computing_since`]'s, or
    /// Check Drawing's, which holds no command back.
    pub(crate) fn computing_shown_since(&self) -> Option<f64> {
        self.computing_since().into_iter().chain(self.drawing_check.as_ref().map(|check| check.started)).reduce(f64::min)
    }

    /// Whether the "Computing" toast can stop what it waits for (#8266): a history command or a
    /// delete's check computing off the window thread. A feature edit applying has its own
    /// dialog, with its own Cancel.
    pub fn can_cancel_computing(&self) -> bool {
        self.deferred.is_some()
            || self.drawing_check.is_some()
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
        crate::drawing_check_job::cancel(self);
        self.deferred = None;
        let save_waits = crate::weld_wait::save_waits(self);
        self.deferred_queue.clear();
        self.redefine_after_finish = None;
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
            let spawned = solidcraft_engine::kernel::kernel_thread("delete check").spawn(move || {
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
                self.set_status(tr!(self, "delete.check_failed"), true);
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

    fn heavy_finished(&mut self, serial: u64, result: &Result<Value, String>) {
        crate::dim_view::heavy_finished(self, serial, result);
        crate::save_typed::heavy_finished(self, serial, result);
        crate::break_links::finished(self, serial, result);
        crate::paste_job::finished(self, serial, result);
        crate::joint_drag::heavy_finished(self, serial, result);
        self.finish_plane_change(serial, result);
        self.finish_landed_with();
    }

    /// Run the command computing as the operation `serial` now, waiting for the rest of its
    /// evaluation: for what can't go on without it.
    pub(crate) fn finish_heavy(&mut self, serial: u64) {
        // It would be refused now, and lands once the file operation is over.
        if self.file_operation_runs() {
            return;
        }
        let Some(mut job) = self.deferred.take_if(|job| job.serial == serial) else { return };
        // A design changed meanwhile was evaluated for nothing: the command computes here.
        if job.revision == self.session.revision && !job.finished() {
            // The browser's page can't wait for its worker.
            #[cfg(not(target_arch = "wasm32"))]
            {
                job.evaluated = Some(job.done.recv().ok().flatten());
            }
        }
        let (id, params) = std::mem::take(&mut job.command);
        let params = crate::joint_drag::params_now(self, serial, params);
        let evaluated = job.evaluated.take().flatten().filter(|_| job.revision == self.session.revision);
        // What it finished counts only for the design it was computed for, as where it lands by itself.
        let whole = job.whole.take().filter(|_| history_finishes(&id) && job.revision == self.session.revision);
        let whole = whole.and_then(|whole| whole.try_recv().ok()).filter(|whole| whole.as_ref().map_or(true, |w| w.is_current(&self.session)));
        let param_changes = (id == CHANGE).then(|| params.clone());
        let r = match whole {
            Some(whole) => self.land_whole(&id, &params, whole),
            None => self.run_evaluated(&id, params, evaluated.as_ref(), job.kept.take()),
        };
        if let Some(params) = param_changes {
            crate::params_dialog::deferred_change_finished(self, &params, r.as_ref().err().map(String::as_str));
        }
        self.heavy_finished(serial, &r);
        let outcome = match r {
            Ok(_) => crate::operations::Outcome::Done,
            Err(e) => crate::operations::Outcome::Failed(crate::friendly_error(&id, &e)),
        };
        crate::operations::ended(self, &format!("history:{serial}"), outcome);
    }

    /// Whether a changed value is still computing, or waits its turn.
    fn change_is_on_its_way(&self) -> bool {
        self.deferred.as_ref().is_some_and(|job| job.command.0 == CHANGE) || self.deferred_queue.iter().any(|(id, _, _)| id == CHANGE)
    }

    /// Land the values changed and not in yet, with what was asked for before them, waiting for the
    /// rest of their evaluation: a save writes the design with them, as it did when they computed
    /// on the window thread. During a file operation, which refuses commands, they land after it.
    pub(crate) fn land_changes(&mut self) {
        while self.change_is_on_its_way() && !self.file_operation_runs() {
            let ahead = (self.deferred.as_ref().map(|job| job.serial), self.deferred_queue.len());
            match self.deferred.as_ref().map(|job| (job.serial, job.whole.is_some() && !history_finishes(&job.command.0))) {
                Some((_, true)) => return,
                Some((serial, false)) => self.finish_heavy(serial),
                None => _ = self.start_next_queued(),
            }
            if ahead == (self.deferred.as_ref().map(|job| job.serial), self.deferred_queue.len()) {
                return;
            }
        }
    }

    /// Start the next command waiting its turn, when none computes. True when it was a paste and is in.
    fn start_next_queued(&mut self) -> bool {
        // One computed whole waits in the queue while it could not land; the others go past it.
        let next = self.deferred_queue.iter().position(|(id, _, _)| !self.whole_waits(id));
        let Some(next) = next.filter(|_| self.deferred.is_none()) else { return false };
        // (the first one may wait for a weld's bead, and those behind it for their turn)
        if crate::weld_wait::holds(self) {
            return false;
        }
        // A quick one would be refused during a file operation: it lands after.
        if self.file_operation_runs() && self.deferred_queue.get(next).is_some_and(|(id, _, _)| id == CHANGE) {
            return false;
        }
        let (id, params, serial) = self.deferred_queue.remove(next);
        if crate::weld_wait::saves(self, &id, &params) {
            return false;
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
        if self.heavy_waiting(serial) {
            return false;
        }
        self.heavy_finished(serial, &r);
        crate::paste_job::runs(&id)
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
        crate::break_links::forget_dropped(self);
        crate::paste_job::forget_dropped(self);
        crate::joint_drag::forget_dropped(self);
        // A drag's release would be refused while a file dialog is open or a file is read or
        // written, and its part go back: it lands after, or before the save that follows. So does a
        // changed value, and a command of the history computed whole.
        let whole = |job: &Deferred| job.whole.is_some() && history_finishes(&job.command.0);
        let waits = |job: &Deferred| job.command.0 == CHANGE || whole(job) || self.released.as_ref().is_some_and(|r| r.is(job.serial));
        if self.deferred.as_ref().is_some_and(waits) && self.file_operation_runs() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        if let Some(job) = &mut self.deferred {
            if !job.finished() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                job.wakes(ctx);
                return;
            }
            let held = self.deferred.as_ref().is_some_and(|job| job.whole.is_some() && self.whole_waits(&job.command.0));
            if held {
                // Something asked for since (Finish Sketch, an undo in the sketch) goes first, or
                // the two would wait for each other; this one is then computed for what it leaves.
                if self.file_operation_runs() || self.deferred_queue.iter().all(|(id, _, _)| self.whole_waits(id)) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return;
                }
                if let Some(mut job) = self.deferred.take() {
                    let (id, params) = std::mem::take(&mut job.command);
                    // In front: those asked for after it stay behind it.
                    self.deferred_queue.insert(0, (id, params, job.serial));
                }
            }
            if let Some(mut job) = self.deferred.take() {
                let (id, params) = std::mem::take(&mut job.command);
                let mut whole = match job.whole.take().map(|whole| whole.try_recv()) {
                    // Its worker is gone: the history's commands can run here as well.
                    Some(Err(_)) if history_finishes(&id) => None,
                    whole => whole.map(|whole| whole.unwrap_or_else(|_| Err(NO_RESULT.into()))),
                };
                let changed = match &mut whole {
                    // What was hidden, turned or picked meanwhile is no change of the design.
                    Some(Ok(prepared)) => {
                        prepared.keep_live_selection(&self.session);
                        if crate::paste_job::selects(&id) {
                            // Such a paste selects what it pasted, whatever was picked before.
                            prepared.whatever_is_selected(&self.session);
                        }
                        // One of the copies computed with it was taken out of the queue.
                        !prepared.is_current(&self.session) || !crate::paste_job::still_ahead(self, job.computed_ahead())
                    }
                    _ => job.revision != self.session.revision,
                };
                let superseded = replaced_by_a_later_one(&id) && self.deferred_queue.first().is_some_and(|(q, _, _)| *q == id);
                let key = format!("history:{}", job.serial);
                if changed {
                    // The design changed meanwhile: computed again for the design as it is now.
                    let params = crate::joint_drag::params_now(self, job.serial, params);
                    let r = self.run_heavy_as(&id, params, job.serial);
                    if r.is_err() {
                        crate::weld_wait::failed(self);
                    }
                    if !self.heavy_waiting(job.serial) {
                        crate::joint_drag::hide_released(self);
                        self.heavy_finished(job.serial, &r);
                    }
                } else if !superseded {
                    // This is playback's own completed step, not a manual history edit.
                    let mut playback = self.timeline_playback.take();
                    let param_changes = (id == "parameters.change").then(|| params.clone());
                    let r = match whole {
                        Some(whole) => {
                            self.big_operation |= crate::now_ms() - job.started >= crate::recovery_ui::BIG_OPERATION_MS;
                            self.land_whole(&id, &params, whole)
                        }
                        None => self.run_evaluated(&id, params, job.evaluated.take().flatten().as_ref(), job.kept.take()),
                    };
                    if let Some(playback) = &mut playback {
                        playback.landed(self);
                    }
                    self.timeline_playback = playback;
                    if let Some(params) = param_changes {
                        crate::params_dialog::deferred_change_finished(self, &params, r.as_ref().err().map(String::as_str));
                    }
                    self.heavy_finished(job.serial, &r);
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
        // Small copies that wait go in together, as many as are done within the wait the window grants
        // any one command: with a frame drawn for each, hundreds of them took twice as long as
        // before they left the window's thread (#42177 review).
        let since = crate::now_ms();
        let wait = self.apply_off_thread;
        let waiting = self.deferred_queue.len();
        while self.start_next_queued()
            && self.deferred_queue.first().is_some_and(|(id, _, _)| crate::paste_job::runs(id))
            && let Some(wait) = wait
        {
            // The next is waited for no longer than what is left of that.
            let spent = std::time::Duration::from_secs_f64((crate::now_ms() - since).max(0.0) / 1000.0);
            let Some(left) = wait.checked_sub(spent).filter(|left| !left.is_zero()) else { break };
            self.apply_off_thread = Some(left);
        }
        self.apply_off_thread = wait;
        // (what one that is in already changed is drawn with the next frame, moved mouse or not)
        if self.deferred_queue.len() != waiting {
            ctx.request_repaint();
        }
        // The queue goes on by itself, whether or not anything on screen moves
        // (#42177 review).
        if self.deferred.is_none() && self.deferred_queue.iter().any(|(id, _, _)| !self.whole_waits(id)) {
            if crate::weld_wait::holds(self) {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            } else {
                ctx.request_repaint();
            }
        } else if self.deferred.is_some() || !self.deferred_queue.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            if let Some(job) = &mut self.deferred {
                job.wakes(ctx);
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
    fn begin_deferred(&mut self, id: &str, params: &Value, serial: u64) -> Start {
        if self.takes_finished(id)
            && let Ok(start) = self.begin_whole(id, params, serial)
        {
            return start;
        }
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
        let spawned = solidcraft_engine::kernel::kernel_thread("history").spawn(move || {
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
            whole: None,
            wake: Default::default(),
            ahead: Vec::new(),
            computed: Default::default(),
        })
    }

    /// Start computing a command whole ([`computes_whole`]) on a copy of the design, prepared as
    /// [`Self::run`] prepares the design. The files it reads are those its caller may read.
    #[cfg(not(target_arch = "wasm32"))]
    fn begin_whole(&mut self, id: &str, params: &Value, serial: u64) -> Result<Start, String> {
        let Some(wait) = self.apply_off_thread else { return Ok(Start::Now(None, None)) };
        if self.file_operation_runs() || self.session.provisional {
            return Ok(Start::Now(None, None));
        }
        crate::sketch_view::prepare_edit(self, id, params)?;
        crate::plugins::sync_policy(self);
        self.session.set_validation(self.preferences.validation);
        self.session.view_up_axis = self.cam.up;
        crate::print_face_ui::sync(&mut self.session, &self.preferences);
        crate::dialogs_library::sync(&mut self.session, &self.preferences);
        let files = crate::break_links::files(self, serial).unwrap_or_else(solidcraft_engine::io::vfs::ThreadContext::current);
        let copy = self.session.scratch();
        let command = (id.to_string(), params.clone());
        let commands = [command.clone()];
        let (ahead, after): (Vec<u64>, Vec<Value>) = crate::paste_job::ahead(self, id, serial).unzip();
        let quality = crate::prefs::drawn_quality(self);
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watching = progress.clone();
        let computed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counting = computed.clone();
        let (tx, done) = std::sync::mpsc::channel();
        let (whole_tx, whole) = std::sync::mpsc::channel::<Whole>();
        let wake = std::sync::Arc::new(std::sync::OnceLock::<egui::Context>::new());
        let window = wake.clone();
        #[cfg(test)]
        let gate = self.apply_gate.clone();
        // It evaluates and meshes a design as OK's worker does (`dialogs::start_applying`), which
        // a thread's default stack is too small for.
        let spawned = solidcraft_engine::kernel::kernel_thread("history").spawn(move || {
            let since = std::time::Instant::now();
            let result = solidcraft_engine::doc::progress::watch(watching.clone(), || {
                files.run(|| {
                    let mut prepared = copy.compute_commands(&commands, None).map_err(|e| e.to_string())?;
                    let [(id, _)] = &commands;
                    for params in after {
                        // One that fails is computed again alone, and says why.
                        if watching.is_cancelled() || since.elapsed() > crate::paste_job::TOGETHER || prepared.execute_after(id, &params).is_err() {
                            break;
                        }
                        counting.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    // Its meshes only spare the window making them: without them it still lands.
                    let _ = prepared.warm_display(quality, || !watching.is_cancelled());
                    Ok(prepared)
                })
            });
            #[cfg(test)]
            if let Some(gate) = gate
                && let Ok(gate) = gate.lock()
            {
                let _ = gate.recv();
            }
            // A cancelled computation skipped features: what it holds is not the design's.
            if !watching.is_cancelled() {
                let _ = whole_tx.send(result);
            }
            let _ = tx.send(None);
            // Else the window looks up to 100 ms later, once for each frame of a paste of hundreds.
            if let Some(window) = window.get() {
                window.request_repaint();
            }
        });
        if spawned.is_err() {
            return Ok(Start::Now(None, None));
        }
        if !wait.is_zero() && !matches!(done.recv_timeout(wait), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
            return Ok(match whole.try_recv() {
                Err(_) if history_finishes(id) => Start::Now(None, None),
                whole => Start::Whole(Box::new(whole.unwrap_or_else(|_| Err(NO_RESULT.into())))),
            });
        }
        Ok(Start::Later(Deferred {
            done,
            evaluated: None,
            started: crate::now_ms(),
            command,
            revision: self.session.revision,
            progress,
            serial,
            kept: None,
            whole: Some(whole),
            wake,
            ahead,
            computed,
        }))
    }

    /// The browser has no threads, and the web app's worker has none of the files a linked design
    /// is in: the page runs the command itself.
    #[cfg(target_arch = "wasm32")]
    fn begin_whole(&mut self, _id: &str, _params: &Value, _serial: u64) -> Result<Start, String> {
        Ok(Start::Now(None, None))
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
            whole: None,
            wake: Default::default(),
            ahead: Vec::new(),
            computed: Default::default(),
        })
    }
}
