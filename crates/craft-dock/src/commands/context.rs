//! Feature `commands` for an app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::commands`], through its egui context: the app publishes its
//! catalogue ([`publish`]) whenever it may have changed, takes the host's runs of it
//! ([`take_runs`]) and answers each ([`answer`]), in that pass or a later one (a job answers when it
//! ends), saying how far a long one is ([`progress`]) and stopping one the host cancels
//! ([`take_cancels`]). The runner carries each to and from the session.

use serde_json::Value;

use super::{CommandSpec, Origin, Request, Run, Side, Taken};
use crate::envelope::{Failure, Progress};
use crate::session::Peer;
use crate::transport::MessageSender;

/// One command the host asked the app to run. Answer it with [`answer`] and its `req`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRequest {
    /// The host's request, which the answer names.
    pub req: u64,
    /// The name of one of the app's commands, in its catalogue: [`admit`] it before running it.
    pub command: String,
    pub params: Value,
    pub origin: Option<Origin>,
    /// The folders the caller's files are kept to; `None`: not confined.
    pub roots: Option<Vec<String>>,
}

/// The app's state of the feature, kept in its egui context between the runner and the app.
#[derive(Clone, Default)]
struct State {
    runs: Vec<RunRequest>,
    answers: Vec<(u64, Result<Value, Failure>)>,
    progress: Vec<Progress>,
    cancels: Vec<u64>,
    published: Option<Vec<CommandSpec>>,
}

fn state_id() -> egui::Id {
    egui::Id::unique("craft_dock::commands")
}

fn with<R>(ctx: &egui::Context, f: impl FnOnce(&mut State) -> R) -> R {
    ctx.data_mut(|data| f(data.get_temp_mut_or_default::<State>(state_id())))
}

/// The commands the host asked for that the app has not taken yet, oldest first.
pub fn take_runs(ctx: &egui::Context) -> Vec<RunRequest> {
    with(ctx, |state| std::mem::take(&mut state.runs))
}

/// Whether `run` may run now, `enabled` being its command's state as the app has it at this
/// moment (an earlier run may have changed it): a disabled one is answered with the refusal
/// ([`super::admit`]) and is not to run.
pub fn admit(ctx: &egui::Context, run: &RunRequest, enabled: &super::Enabled) -> bool {
    match super::admit(&run.command, enabled) {
        Ok(()) => true,
        Err(refusal) => {
            answer(ctx, run.req, Err(refusal));
            false
        }
    }
}

/// The reply of command request `req`, or its failure: [`super::failed`] for one that ran and
/// failed, [`Failure::cancelled`] for one it stopped.
pub fn answer(ctx: &egui::Context, req: u64, result: Result<Value, Failure>) {
    with(ctx, |state| state.answers.push((req, result)));
}

/// How far the long command of request `req` is, in its own unit; the runner sends the newest, at
/// most [`crate::envelope::PROGRESS_PER_SECOND`] times a second.
pub fn progress(ctx: &egui::Context, req: u64, done: f64, total: Option<f64>, message: Option<String>) {
    with(ctx, |state| state.progress.push(Progress { req, done, total, message }));
}

/// The requests the host cancelled after the app took them: stop each and answer it (with its
/// result if it finished first, or [`Failure::cancelled`]).
pub fn take_cancels(ctx: &egui::Context) -> Vec<u64> {
    with(ctx, |state| std::mem::take(&mut state.cancels))
}

/// The app's catalogue as it is now: the host runs only its commands, and only those enabled. Call
/// it whenever it may have changed (each pass is cheap: the runner compares and sends only a
/// change).
pub fn publish(ctx: &egui::Context, commands: Vec<CommandSpec>) {
    with(ctx, |state| state.published = Some(commands));
}

/// The runner: hand the host's runs to the app before a pass.
pub(crate) fn give(ctx: &egui::Context, runs: Vec<RunRequest>) {
    if !runs.is_empty() {
        with(ctx, |state| state.runs.extend(runs));
    }
}

/// The runner: the host cancelled request `req`. Returns whether the app had not taken it yet, in
/// which case it is withdrawn and the runner answers it.
pub(crate) fn cancel(ctx: &egui::Context, req: u64) -> bool {
    with(ctx, |state| {
        let before = state.runs.len();
        state.runs.retain(|run| run.req != req);
        let withdrawn = state.runs.len() != before;
        if !withdrawn {
            state.cancels.push(req);
        }
        withdrawn
    })
}

/// The runner: the app's answers and progress since the last call.
pub(crate) fn answers(ctx: &egui::Context) -> (Vec<(u64, Result<Value, Failure>)>, Vec<Progress>) {
    with(ctx, |state| (std::mem::take(&mut state.answers), std::mem::take(&mut state.progress)))
}

/// The runner: the catalogue the app published since the last call.
pub(crate) fn published(ctx: &egui::Context) -> Option<Vec<CommandSpec>> {
    with(ctx, |state| state.published.take())
}

/// The runner of a guest whose session is its own (a page in the host's `iframe`): it carries the
/// host's runs from the session to the app's context, and the app's catalogue, answers and
/// progress back, as [`crate::eframe_guest::run`] does for the desktop's guest.
pub struct Runner {
    side: Side,
    ctx: egui::Context,
}

impl Runner {
    /// The runner of the app drawn in `ctx`, which it wakes when the host asks something.
    pub fn new(ctx: egui::Context) -> Self {
        Self { side: Side::default(), ctx }
    }

    /// The host's request `req` of the feature: answered from the catalogue, or a run handed to the
    /// app.
    pub fn take<S: MessageSender, K>(&mut self, peer: &mut Peer<S, K>, req: u64, request: Request) -> crate::Result<()> {
        match self.side.take(req, request) {
            Taken::Answer(answer) => self.answer(peer, req, answer),
            Taken::Run(Run { name, params, origin, roots }) => {
                give(&self.ctx, vec![RunRequest { req, command: name, params, origin, roots }]);
                self.ctx.request_repaint();
                Ok(())
            }
        }
    }

    /// The host cancelled request `req`: whether it was one of the app's runs. One the app had not
    /// taken is answered as cancelled here; one it took it stops and answers.
    pub fn cancel<S: MessageSender, K>(&mut self, peer: &mut Peer<S, K>, req: u64) -> crate::Result<bool> {
        if !self.side.runs(req) {
            return Ok(false);
        }
        if cancel(&self.ctx, req) {
            self.answer(peer, req, Err(Failure::cancelled()))?;
        }
        self.ctx.request_repaint();
        Ok(true)
    }

    /// After the app's pass: its catalogue when it changed, its answers, and its progress at the
    /// session's pace.
    pub fn pump<S: MessageSender, K>(&mut self, peer: &mut Peer<S, K>) -> crate::Result<()> {
        if let Some(catalogue) = published(&self.ctx) {
            let count = catalogue.len();
            if let Some(changed) = self.side.publish(catalogue) {
                log::info!("dock: the app's catalogue changed, {count} commands");
                peer.note(&changed, Vec::new())?;
            }
        }
        let (answers, progress) = answers(&self.ctx);
        for (req, result) in answers {
            self.answer(peer, req, result)?;
        }
        for progress in progress {
            self.side.progress(progress);
        }
        for progress in self.side.pending_progress() {
            if peer.progress(&progress)? || !peer.awaits(progress.req) {
                self.side.progress_sent(progress.req);
            }
        }
        Ok(())
    }

    fn answer<S: MessageSender, K>(&mut self, peer: &mut Peer<S, K>, req: u64, result: Result<Value, Failure>) -> crate::Result<()> {
        self.side.answered(req);
        peer.answer(req, result).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_reach_the_app_and_answers_the_runner_once() {
        let ctx = egui::Context::default();
        let run = RunRequest { req: 7, command: "mesh.generate".into(), params: serde_json::json!({}), origin: None, roots: None };
        give(&ctx, vec![run.clone()]);
        assert_eq!(take_runs(&ctx), vec![run]);
        assert!(take_runs(&ctx).is_empty());
        answer(&ctx, 7, Ok(serde_json::json!({"elements": 10})));
        progress(&ctx, 8, 1.0, Some(4.0), None);
        let (answered, progressed) = answers(&ctx);
        assert_eq!(answered, vec![(7, Ok(serde_json::json!({"elements": 10})))]);
        assert_eq!(progressed.len(), 1);
        assert!(answers(&ctx).0.is_empty());
    }

    /// A run cancelled before the app took it is withdrawn; one it took is handed to it to stop.
    #[test]
    fn a_cancel_withdraws_a_run_not_taken_and_tells_the_app_of_one_taken() {
        let ctx = egui::Context::default();
        let run = |req| RunRequest { req, command: "solve.run".into(), params: serde_json::json!({}), origin: None, roots: None };
        give(&ctx, vec![run(1), run(2)]);
        assert!(cancel(&ctx, 1));
        assert_eq!(take_runs(&ctx), vec![run(2)]);
        assert!(!cancel(&ctx, 2));
        assert_eq!(take_cancels(&ctx), vec![2]);
    }
}
