//! Feature `commands` (docs/docking-protocol.md, Commands): each side publishes a catalogue of its
//! commands (`commands.list`, `commands.changed`) and runs the other side's by name
//! (`commands.run`), both ways: one control layer for both apps. A long command keeps its request
//! open as a job, says how far it is (`core.progress`) and stops on `core.cancel`.
//!
//! The wire: [`Request`] and [`Note`], whichever side sends them. The host's side is
//! [`crate::host::Host`]'s. An app run by [`crate::eframe_guest::run`] with
//! [`crate::eframe_guest::Options::commands`] works through its egui context:
//!
//! - it publishes its catalogue ([`publish`]) whenever it may have changed; the runner answers
//!   `commands.list` from it and says `commands.changed` when it did;
//! - it takes the host's runs ([`take_runs`]) and answers each ([`answer`]), in that pass or a later
//!   one (a job answers when it ends), saying how far a long one is ([`progress`]) and stopping one
//!   the host cancels ([`take_cancels`]);
//! - it runs the host's commands ([`run_on_host`], answered in [`take_host_answers`]) from the
//!   host's catalogue ([`host_catalogue`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::envelope::{Class, Failure};
use crate::protocol::codes;
use crate::session::{Empty, messages};

/// Feature `commands`, version 2: the catalogue and runs both ways. (Version 1, the prototype's,
/// was `commands.run` alone, host to guest.)
pub const COMMANDS: (&str, u32) = ("commands", 2);

/// What a command may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    /// Nothing: it reads.
    Read,
    /// The app's own work (FieldCraft's study, SolidCraft's selection and view).
    Work,
    /// The shared design.
    Design,
    /// Files outside the app.
    Export,
}

/// Whether a command can run now, and if not, why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enabled {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Enabled {
    pub const YES: Enabled = Enabled { ok: true, reason: None };

    /// Disabled, for `reason`.
    pub fn no(reason: impl Into<String>) -> Self {
        Enabled { ok: false, reason: Some(reason.into()) }
    }
}

/// One command of a side's catalogue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandSpec {
    /// Its id in its own app (FieldCraft: `mesh.tet.generate`).
    pub name: String,
    pub title: String,
    pub description: String,
    /// JSON Schema of what it takes.
    pub params: Value,
    /// JSON Schema of what it answers.
    pub result: Value,
    pub effect: Effect,
    /// It runs as a job: its request stays open until the job ends, with progress on the way.
    pub long: bool,
    pub enabled: Enabled,
}

/// `commands.list`'s answer: a side's catalogue, and its revision, which `commands.changed` names.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalogue {
    pub commands: Vec<CommandSpec>,
    pub revision: u32,
}

impl Catalogue {
    /// The command named `name`.
    pub fn find(&self, name: &str) -> Option<&CommandSpec> {
        self.commands.iter().find(|command| command.name == name)
    }

    /// Take `commands` as the catalogue: returns the new revision when they differ from the last.
    pub fn publish(&mut self, commands: Vec<CommandSpec>) -> Option<u32> {
        if commands == self.commands {
            return None;
        }
        self.commands = commands;
        self.revision = self.revision.wrapping_add(1);
        Some(self.revision)
    }

    /// Whether `name` may run now: the failure when it is not in the catalogue or not enabled.
    pub fn check(&self, name: &str) -> Result<(), Failure> {
        match self.find(name) {
            None => Err(unknown(name)),
            Some(CommandSpec { enabled: Enabled { ok: false, reason }, .. }) => Err(Failure::new(
                Class::Unavailable,
                codes::COMMAND_DISABLED,
                format!("`{name}` cannot run now: {}", reason.as_deref().unwrap_or("it is disabled")),
            )),
            Some(_) => Ok(()),
        }
    }
}

/// Who asked for a run, for logs and undo labels only: a command never behaves differently by
/// origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    Ui,
    Script,
    Agent,
}

/// `commands.run`'s params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub name: String,
    pub params: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

/// `commands.changed`'s params.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    pub revision: u32,
}

messages! {
    /// The requests of feature `commands`, either side's.
    pub enum Request {
        "commands.list" (COMMANDS) => List(Empty) -> Catalogue,
        "commands.run" (COMMANDS) => Run(Run) -> Value,
    }
}

messages! {
    /// The notes of feature `commands`, either side's.
    pub enum Note {
        "commands.changed" (COMMANDS) => Changed(Changed),
    }
}

/// The failure for command `name`, which the side does not have.
pub fn unknown(name: &str) -> Failure {
    Failure::new(Class::Unavailable, codes::UNKNOWN_COMMAND, format!("no command `{name}`"))
}

/// The failure of a command that ran and failed, for `reason`.
pub fn failed(reason: impl Into<String>) -> Failure {
    Failure::refused(codes::COMMAND_FAILED, reason)
}

// ---------------------------------------------------------------------------------------------
// The app's side, through its egui context
// ---------------------------------------------------------------------------------------------

/// One command the host asked the app to run. Answer it with [`answer`] and its `req`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRequest {
    /// The host's request, which the answer names.
    pub req: u64,
    /// The name of one of the app's commands, from its catalogue.
    pub command: String,
    pub params: Value,
    pub origin: Option<Origin>,
}

/// How far the work on request `req` is, in the command's own unit (`total` unknown when absent).
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub req: u64,
    pub done: f64,
    pub total: Option<f64>,
    pub message: Option<String>,
}

/// The app's state of the feature, kept in its egui context between the runner and the app.
#[derive(Clone, Default)]
struct State {
    runs: Vec<RunRequest>,
    answers: Vec<(u64, Result<Value, Failure>)>,
    progress: Vec<Progress>,
    cancels: Vec<u64>,
    published: Option<Vec<CommandSpec>>,
    host_catalogue: Option<Catalogue>,
    /// The app's runs of the host's commands not sent yet, by the ticket they answer to.
    to_host: Vec<(u64, Run)>,
    last_ticket: u64,
    host_answers: Vec<(u64, Result<Value, Failure>)>,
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

/// The reply of command request `req`, or its failure: [`unknown`] for a command the app does not
/// have, [`failed`] for one that ran and failed, [`Failure::cancelled`] for one it stopped.
pub fn answer(ctx: &egui::Context, req: u64, result: Result<Value, Failure>) {
    with(ctx, |state| state.answers.push((req, result)));
}

/// How far the long command of request `req` is; the runner sends the newest, at most
/// [`crate::envelope::PROGRESS_PER_SECOND`] times a second.
pub fn progress(ctx: &egui::Context, req: u64, done: f64, total: Option<f64>, message: Option<String>) {
    with(ctx, |state| state.progress.push(Progress { req, done, total, message }));
}

/// The requests the host cancelled after the app took them: stop each and answer it (with its
/// result if it finished first, or [`Failure::cancelled`]).
pub fn take_cancels(ctx: &egui::Context) -> Vec<u64> {
    with(ctx, |state| std::mem::take(&mut state.cancels))
}

/// The app's catalogue as it is now. Call it whenever it may have changed (each pass is cheap: the
/// runner compares and sends only a change).
pub fn publish(ctx: &egui::Context, commands: Vec<CommandSpec>) {
    with(ctx, |state| state.published = Some(commands));
}

/// The host's catalogue, once the host sent it (feature `commands` agreed); kept current.
pub fn host_catalogue(ctx: &egui::Context) -> Option<Catalogue> {
    with(ctx, |state| state.host_catalogue.clone())
}

/// Run the host's command `name` with `params`. Returns the ticket its answer carries in
/// [`take_host_answers`].
pub fn run_on_host(ctx: &egui::Context, name: &str, params: Value, origin: Option<Origin>) -> u64 {
    with(ctx, |state| {
        state.last_ticket += 1;
        let ticket = state.last_ticket;
        state.to_host.push((ticket, Run { name: name.to_owned(), params, origin }));
        ticket
    })
}

/// The host's answers to the app's runs, by ticket, since the last call.
pub fn take_host_answers(ctx: &egui::Context) -> Vec<(u64, Result<Value, Failure>)> {
    with(ctx, |state| std::mem::take(&mut state.host_answers))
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

/// The runner: the host's catalogue.
pub(crate) fn give_host_catalogue(ctx: &egui::Context, catalogue: Catalogue) {
    with(ctx, |state| state.host_catalogue = Some(catalogue));
}

/// The runner: the app's runs of the host's commands to send.
pub(crate) fn to_host(ctx: &egui::Context) -> Vec<(u64, Run)> {
    with(ctx, |state| std::mem::take(&mut state.to_host))
}

/// The runner: the host answered the app's run `ticket`.
pub(crate) fn give_host_answer(ctx: &egui::Context, ticket: u64, result: Result<Value, Failure>) {
    with(ctx, |state| state.host_answers.push((ticket, result)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &str, enabled: Enabled) -> CommandSpec {
        CommandSpec {
            name: name.into(),
            title: name.into(),
            description: String::new(),
            params: serde_json::json!({"type": "object"}),
            result: serde_json::json!({}),
            effect: Effect::Read,
            long: false,
            enabled,
        }
    }

    #[test]
    fn requests_reach_the_app_and_answers_the_runner_once() {
        let ctx = egui::Context::default();
        let run = RunRequest { req: 7, command: "mesh.generate".into(), params: serde_json::json!({}), origin: None };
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
        let run = |req| RunRequest { req, command: "solve.run".into(), params: serde_json::json!({}), origin: None };
        give(&ctx, vec![run(1), run(2)]);
        assert!(cancel(&ctx, 1));
        assert_eq!(take_runs(&ctx), vec![run(2)]);
        assert!(!cancel(&ctx, 2));
        assert_eq!(take_cancels(&ctx), vec![2]);
    }

    /// A catalogue's revision moves only when it changes; a command it lacks or has disabled is
    /// refused with the reason.
    #[test]
    fn the_catalogue_revises_on_change_and_checks_runs() {
        let mut catalogue = Catalogue::default();
        assert_eq!(catalogue.publish(vec![spec("a", Enabled::YES)]), Some(1));
        assert_eq!(catalogue.publish(vec![spec("a", Enabled::YES)]), None);
        assert_eq!(catalogue.publish(vec![spec("a", Enabled::no("no model"))]), Some(2));
        assert_eq!(catalogue.check("b").map_err(|f| f.code), Err(codes::UNKNOWN_COMMAND.to_owned()));
        let disabled = catalogue.check("a").expect_err("disabled");
        assert_eq!((disabled.class, disabled.code.as_str()), (Class::Unavailable, codes::COMMAND_DISABLED));
        assert!(disabled.message.contains("no model"));
    }
}
