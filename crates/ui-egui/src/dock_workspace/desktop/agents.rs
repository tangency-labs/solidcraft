//! The docked app's MCP tools for SolidCraft's agents (feature `mcp`): a provider in the window's
//! registry ([`crate::docked_tools`]) whose calls go to the app over its docking session, with
//! their roots, progress and cancel.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use craft_dock::AppInfo;
use craft_dock::envelope::{BAD_PARAMS, Class, Failure, Progress};
use craft_dock::host::Host;
use craft_dock::mcp::MCP;
use serde_json::Value;
use solidcraft_control::docked::Ended;

use crate::docked_tools::{Registry, ToolCall, ToolProvider};

/// What the provider in the registry shares with the session: the app's tools as last listed, and
/// the calls not sent yet.
#[derive(Default)]
struct Shared {
    tools: Vec<Value>,
    outbox: Vec<ToolCall>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Provider {
    app: AppInfo,
    shared: Arc<Mutex<Shared>>,
}

impl ToolProvider for Provider {
    fn id(&self) -> &str {
        &self.app.id
    }

    fn name(&self) -> &str {
        &self.app.name
    }

    fn tools(&self) -> Vec<Value> {
        lock(&self.shared).tools.clone()
    }

    fn call(&mut self, call: ToolCall) {
        lock(&self.shared).outbox.push(call);
    }
}

/// A call sent to the app, waiting for its answer.
struct Sent {
    answer: Box<dyn FnOnce(Ended) + Send>,
    progress: Box<dyn Fn(solidcraft_control::Progress) + Send + Sync>,
    cancel: Arc<AtomicBool>,
    /// The app was asked to stop it.
    cancel_sent: bool,
}

/// The docked app's tools as this window serves them to its agents.
#[derive(Default)]
pub(super) struct Agents {
    /// The app, once its session agreed `mcp`.
    app: Option<AppInfo>,
    /// Whether its provider is in the registry.
    registered: bool,
    shared: Arc<Mutex<Shared>>,
    sent: HashMap<u64, Sent>,
    /// Its tools changed since the registry was told.
    changed: bool,
}

impl Agents {
    /// The session started: an app that serves tools is asked for them.
    pub(super) fn connected(&mut self, host: &mut Host, app: AppInfo) {
        if !host.speaks(MCP) {
            return;
        }
        self.app = Some(app);
        self.list(host);
    }

    /// Ask the app for its tools: at the start, and each time it says they changed.
    pub(super) fn list(&mut self, host: &mut Host) {
        if let Err(e) = host.mcp_tools() {
            log::warn!("dock: the docked app's tools were not asked for: {e}");
        }
    }

    /// The app's tools.
    pub(super) fn listed(&mut self, result: Result<Vec<Value>, Failure>) {
        match result {
            Ok(tools) => {
                lock(&self.shared).tools = tools;
                self.changed = true;
            }
            Err(failure) => log::warn!("dock: the docked app did not list its tools: {failure}"),
        }
    }

    /// The answer to call `req`.
    pub(super) fn called(&mut self, req: u64, result: Result<Value, Failure>) {
        if let Some(sent) = self.sent.remove(&req) {
            (sent.answer)(ended(result));
        }
    }

    /// How far call `progress.req` is.
    pub(super) fn progress(&mut self, progress: &Progress) {
        if let Some(sent) = self.sent.get(&progress.req) {
            (sent.progress)(solidcraft_control::Progress { done: progress.done, total: progress.total, message: progress.message.clone() });
        }
    }

    /// Each frame: the provider joins the registry, which hears of changed tools; the calls the
    /// agents made go to the app, and the cancels they asked for.
    pub(super) fn sync(&mut self, host: &mut Host, registry: &mut Registry) {
        if let Some(app) = self.app.clone().filter(|_| !self.registered) {
            registry.register(Box::new(Provider { app, shared: Arc::clone(&self.shared) }));
            self.registered = true;
        }
        if std::mem::take(&mut self.changed) {
            registry.tools_changed();
        }
        let calls = std::mem::take(&mut lock(&self.shared).outbox);
        for call in calls {
            match host.mcp_call(&call.name, call.arguments, call.roots, call.timeout) {
                Ok(req) => {
                    self.sent.insert(req, Sent { answer: call.answer, progress: call.progress, cancel: call.cancel, cancel_sent: false });
                }
                Err(e) => (call.answer)(Ended::Failed(e.to_string())),
            }
        }
        for (req, sent) in &mut self.sent {
            if !sent.cancel_sent && sent.cancel.load(Ordering::SeqCst) {
                sent.cancel_sent = true;
                // An app that does not stop within the grace has the call settled as cancelled.
                if let Err(e) = host.cancel_within(*req, craft_dock::mcp::CANCEL_GRACE) {
                    log::warn!("dock: the cancel of tool call {req} was not sent: {e}");
                }
            }
        }
    }

    /// The session is over (`reason`): the provider leaves the registry, and every call still
    /// waiting fails.
    pub(super) fn end(&mut self, registry: &mut Registry, reason: &str) {
        if let Some(app) = self.app.take().filter(|_| self.registered) {
            registry.unregister(&app.id);
        }
        self.registered = false;
        let waiting = std::mem::take(&mut lock(&self.shared).outbox);
        for call in waiting {
            (call.answer)(Ended::Failed(reason.to_owned()));
        }
        for (_, sent) in self.sent.drain() {
            (sent.answer)(Ended::Failed(reason.to_owned()));
        }
    }
}

/// How a call ended, from the app's answer.
fn ended(result: Result<Value, Failure>) -> Ended {
    match result {
        Ok(result) => Ended::Result(result),
        Err(failure) if failure.code == BAD_PARAMS => Ended::BadParams(failure.message),
        Err(failure) if failure.class == Class::Cancelled => Ended::Cancelled(failure.to_string()),
        Err(failure) => Ended::Failed(failure.to_string()),
    }
}
