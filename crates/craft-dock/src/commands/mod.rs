//! Feature `commands` (docs/docking-protocol.md, Commands): each side publishes a catalogue of its
//! commands (`commands.list`, `commands.changed`) and runs the other side's by name
//! (`commands.run`). A long command keeps its request open as a job, says how far it is
//! (`core.progress`) and stops on `core.cancel`.
//!
//! This module is the feature's wire ([`Request`], [`Note`] and their types) and the state a side
//! keeps of it ([`Side`]: its catalogue, the other side's runs of it, their progress), which the
//! host and the guest each hold. An app run by [`crate::eframe_guest::run`] reaches it through its
//! egui context ([`context`], whose functions are re-exported here).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::envelope::{Class, Failure, Progress};
use crate::protocol::codes;
use crate::session::{Empty, messages};

pub mod context;
pub use context::{RunRequest, admit as admit_run, answer, progress, publish, take_cancels, take_runs};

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
}

/// Whether command `name` may run, `enabled` being its state: the refusal
/// (`commands.disabled`, with `enabled`'s reason) when it may not.
pub fn admit(name: &str, enabled: &Enabled) -> Result<(), Failure> {
    match enabled {
        Enabled { ok: false, reason } => Err(disabled(name, reason.as_deref().unwrap_or("it is disabled"))),
        Enabled { ok: true, .. } => Ok(()),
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
    /// Host to guest: the folders the caller's files are kept to, as `mcp.call`'s `roots`; the
    /// guest refuses any other path. Without them the caller is not confined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roots: Option<Vec<String>>,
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

/// The failure for command `name`, which cannot run now, for `reason` (its `enabled.reason`).
pub fn disabled(name: &str, reason: &str) -> Failure {
    Failure::new(Class::Unavailable, codes::COMMAND_DISABLED, format!("`{name}` cannot run now: {reason}"))
}

/// The failure of a command that ran and failed, for `reason`.
pub fn failed(reason: impl Into<String>) -> Failure {
    Failure::refused(codes::COMMAND_FAILED, reason)
}

/// What a side makes of the other side's `commands.*` request.
#[derive(Debug, PartialEq)]
pub enum Taken {
    /// Answer it now with this.
    Answer(Result<Value, Failure>),
    /// Run this command of the side's catalogue once the app admits it as enabled now
    /// ([`admit`]); answer when it ends.
    Run(Run),
}

/// One side's state of the feature: its catalogue, the other side's runs of its commands still
/// open, and the newest progress of each not sent yet.
#[derive(Debug, Default)]
pub struct Side {
    catalogue: Catalogue,
    runs: HashSet<u64>,
    progress: HashMap<u64, Progress>,
}

impl Side {
    /// Take `commands` as the side's catalogue: the note to send when it changed.
    pub fn publish(&mut self, commands: Vec<CommandSpec>) -> Option<Note> {
        self.catalogue.publish(commands).map(|revision| Note::Changed(Changed { revision }))
    }

    /// The other side's request `req`: a list is answered from the catalogue; a run of a command
    /// the catalogue lacks is refused, and one it has is to run, and is open until
    /// [`Side::answered`]. Whether it is enabled is the app's to say when it runs it ([`admit`]):
    /// an earlier run may have changed it since the catalogue was published.
    pub fn take(&mut self, req: u64, request: Request) -> Taken {
        match request {
            Request::List(Empty {}) => Taken::Answer(serde_json::to_value(&self.catalogue).map_err(unwritable)),
            Request::Run(run) => match self.catalogue.find(&run.name) {
                None => Taken::Answer(Err(unknown(&run.name))),
                Some(_) => {
                    self.runs.insert(req);
                    Taken::Run(run)
                }
            },
        }
    }

    /// Whether `req` is the other side's run of one of this side's commands, still open: a
    /// `core.cancel` of it stops the run.
    pub fn runs(&self, req: u64) -> bool {
        self.runs.contains(&req)
    }

    /// Request `req` was answered: it is no longer a run, nor has progress to send.
    pub fn answered(&mut self, req: u64) {
        self.runs.remove(&req);
        self.progress.remove(&req);
    }

    /// The newest progress on run `progress.req`, to send when the session's pace allows.
    pub fn progress(&mut self, progress: Progress) {
        if self.runs(progress.req) {
            self.progress.insert(progress.req, progress);
        }
    }

    /// The progress waiting to be sent.
    pub fn pending_progress(&self) -> Vec<Progress> {
        self.progress.values().cloned().collect()
    }

    /// Progress on `req` was sent.
    pub fn progress_sent(&mut self, req: u64) {
        self.progress.remove(&req);
    }
}

/// A catalogue or reply that did not write: a bug of the side that answers.
fn unwritable(e: serde_json::Error) -> Failure {
    Failure::new(Class::Defect, crate::envelope::UNWRITABLE, format!("the answer did not write: {e}"))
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

    /// A catalogue's revision moves only when it changes; a disabled command is refused with its
    /// reason.
    #[test]
    fn the_catalogue_revises_on_change_and_checks_runs() {
        let mut catalogue = Catalogue::default();
        assert_eq!(catalogue.publish(vec![spec("a", Enabled::YES)]), Some(1));
        assert_eq!(catalogue.publish(vec![spec("a", Enabled::YES)]), None);
        assert_eq!(catalogue.publish(vec![spec("a", Enabled::no("no model"))]), Some(2));
        let disabled = admit("a", &catalogue.find("a").expect("a").enabled).expect_err("disabled");
        assert_eq!((disabled.class, disabled.code.as_str()), (Class::Unavailable, codes::COMMAND_DISABLED));
        assert!(disabled.message.contains("no model"));
    }

    /// A side answers a list from its catalogue, refuses a run of a command it lacks, and holds one
    /// it has as a run until answered, disabled in the catalogue or not (the app admits it when it
    /// runs); progress is kept only for an open run.
    #[test]
    fn a_side_lists_refuses_and_holds_runs() {
        let mut side = Side::default();
        assert_eq!(side.publish(vec![spec("a", Enabled::no("no model"))]), Some(Note::Changed(Changed { revision: 1 })));
        assert!(matches!(side.take(1, Request::List(Empty {})), Taken::Answer(Ok(_))));
        let refused = side.take(2, Request::Run(Run { name: "b".into(), params: Value::Null, origin: None, roots: None }));
        assert!(matches!(refused, Taken::Answer(Err(Failure { class: Class::Unavailable, .. }))));
        assert!(!side.runs(2));
        let asked = Run { name: "a".into(), params: Value::Null, origin: Some(Origin::Agent), roots: Some(vec!["/work".into()]) };
        assert_eq!(side.take(3, Request::Run(asked.clone())), Taken::Run(asked));
        assert!(side.runs(3));
        side.progress(Progress { req: 3, done: 1.0, total: None, message: None });
        side.progress(Progress { req: 9, done: 1.0, total: None, message: None });
        assert_eq!(side.pending_progress().len(), 1, "progress only on an open run");
        side.answered(3);
        assert!(!side.runs(3) && side.pending_progress().is_empty());
    }
}
