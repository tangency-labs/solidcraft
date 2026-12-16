//! The docked app's MCP tools for SolidCraft's agents (feature `mcp`): a provider in the window's
//! registry ([`crate::docked_tools`]) whose calls go to the app over its docking session. Each
//! call is a delegated control request ([`solidcraft_control::Delegations`]): its progress is
//! reported from the first update, a cancel asks the app to stop, and it is answered once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use craft_dock::AppInfo;
use craft_dock::HostSession;
use craft_dock::envelope::{BAD_PARAMS, Class, Failure, Progress};
use craft_dock::mcp::MCP;
use craft_dock::session::CANCEL_GRACE;
use craft_dock::transport::MessageSender;
use serde_json::{Value, json};
use solidcraft_control::Delegations;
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

/// The docked app's tools as this window serves them to its agents.
#[derive(Default)]
pub(super) struct Agents {
    /// The app, once its session agreed `mcp`.
    app: Option<AppInfo>,
    /// Whether its provider is in the registry.
    registered: bool,
    shared: Arc<Mutex<Shared>>,
    /// The calls sent to the app, by the session's request: each one's delegated request.
    sent: HashMap<u64, u64>,
    /// Its tools changed since the registry was told.
    changed: bool,
}

impl Agents {
    /// The session started: an app that serves tools is asked for them.
    pub(super) fn connected<S: MessageSender>(&mut self, host: &mut HostSession<S>, app: AppInfo) {
        if !host.speaks(MCP) {
            return;
        }
        self.app = Some(app);
        self.list(host);
    }

    /// Ask the app for its tools: at the start, and each time it says they changed.
    pub(super) fn list<S: MessageSender>(&mut self, host: &mut HostSession<S>) {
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

    /// The answer to call `req`, when it is one of these calls.
    pub(super) fn called(&mut self, delegated: &mut Delegations, req: u64, result: Result<Value, Failure>) {
        if let Some(key) = self.sent.remove(&req) {
            delegated.answer(key, json!({"ok": true, "result": ended(result)}));
        }
    }

    /// How far call `progress.req` is. Returns whether it is one of these calls.
    pub(super) fn progress(&self, delegated: &Delegations, progress: Progress) -> bool {
        let Some(key) = self.sent.get(&progress.req) else { return false };
        let Progress { done, total, message, .. } = progress;
        delegated.report(*key, solidcraft_control::Progress { done, total, message })
    }

    /// Each frame: the provider joins the registry, which hears of changed tools; the calls the
    /// agents made go to the app, and the cancels they asked for, each with [`CANCEL_GRACE`] to
    /// stop before it is answered as cancelled.
    pub(super) fn sync<S: MessageSender>(
        &mut self,
        host: &mut HostSession<S>,
        registry: &mut Registry,
        delegated: &mut Delegations,
        ctx: &egui::Context,
    ) {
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
                    self.sent.insert(req, call.key);
                }
                Err(e) => {
                    delegated.answer(call.key, json!({"ok": true, "result": Ended::Failed(e.to_string())}));
                }
            }
        }
        for (req, key) in &self.sent {
            if delegated.take_stop(*key) {
                match host.cancel_within(*req, CANCEL_GRACE) {
                    // The frame after the grace settles it, should nothing else wake the window.
                    Ok(_) => ctx.request_repaint_after(CANCEL_GRACE),
                    Err(e) => log::warn!("dock: the cancel of tool call {req} was not sent: {e}"),
                }
            }
        }
    }

    /// The session is over (`reason`): the provider leaves the registry, and every call still
    /// waiting fails.
    pub(super) fn end(&mut self, registry: &mut Registry, delegated: &mut Delegations, reason: &str) {
        if let Some(app) = self.app.take().filter(|_| self.registered) {
            registry.unregister(&app.id);
        }
        self.registered = false;
        let waiting = std::mem::take(&mut lock(&self.shared).outbox);
        let keys: Vec<u64> = waiting.into_iter().map(|call| call.key).chain(self.sent.drain().map(|(_, key)| key)).collect();
        for key in keys {
            delegated.answer(key, json!({"ok": true, "result": Ended::Failed(reason.to_owned())}));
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
