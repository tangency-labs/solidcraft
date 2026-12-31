//! The bridge to a running app over its loopback control port: [`Remote`], and [`Auto`], which
//! gives way to it. Native only, as the shared control client is: the browser build drives the
//! app through the page instead.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use solidcraft_control::client::{CallError, Connection, MAX_REPLY, Request, WaitProgress, outcome};
use solidcraft_engine::control_pending;
use solidcraft_engine::panels::ActionSink;
use solidcraft_engine::panels::commands::LayoutCatalogue;
use solidcraft_engine::schema::ParamCheck;
use solidcraft_mcp_server::ProgressReporter;

use super::{Backend, BatchCallError, ChangeEvent, DesignState, Headless, Revisions, SubscribeOutcome, step_command};

/// How long the app may take to answer `mcp.options`: the window answers it within a frame, so a
/// longer wait means the app is busy and the server asks again on a later call.
const OPTIONS_TIMEOUT: Duration = Duration::from_secs(2);

/// How long the app may take to answer `document.revision` when observing design changes.
const REVISION_TIMEOUT: Duration = Duration::from_secs(2);

/// Default `assistant.wait` duration when `timeout_ms` is omitted.
const DEFAULT_ASSISTANT_WAIT_MS: u64 = 30_000;
/// Maximum `assistant.wait` duration accepted by the app.
const MAX_ASSISTANT_WAIT_MS: u64 = 120_000;
/// Extra socket read margin above `assistant.wait`'s `timeout_ms` so the app's timeout reply
/// arrives before the TCP client gives up.
const ASSISTANT_WAIT_MARGIN_MS: u64 = 5_000;

/// How long to wait for a request still running (tests shorten them).
#[cfg(test)]
pub(crate) use solidcraft_control::client::Waits;

/// The level a control reply says its request was checked at (#9184), if it says one.
fn echoed(v: &Value) -> Option<ParamCheck> {
    v.get("param_check").and_then(Value::as_str).and_then(ParamCheck::parse)
}

/// The design's revisions around a command, from its reply; `resent` when it was sent twice.
fn revisions(reply: &Value, resent: bool) -> Revisions {
    match (reply["revisions"]["before"].as_u64(), reply["revisions"]["after"].as_u64()) {
        (Some(before), Some(after)) => Revisions::Said { before: (!resent).then_some(before), after },
        _ => Revisions::Unsaid,
    }
}

/// A running SolidCraft app reached through its loopback control port
/// (`solidcraft --control PORT`): the shared control client ([`Connection`]), with the agent's
/// folders on every request and the calls checked against their commands' contracts.
pub struct Remote {
    conn: Connection,
    /// When created as a side-channel for an active [`Remote`], carries the primary connection's
    /// owner token so `control.cancel` can cancel that connection's active request.
    cancel_target_owner: Option<String>,
    /// How calls are checked (`--param-check`): by the app, when it checks a request's own
    /// level, else here before they are sent.
    param_check: ParamCheck,
    /// Whether the connected app checks a request's `param_check` itself (#9184), asked once per
    /// connection (the connection's serial number beside it); `None` until asked.
    app_checks: Option<(u64, bool)>,
    /// Optional features this bridge checks before sending a request that needs them.
    optional_capabilities: Option<(u64, OptionalCapabilities)>,
    /// The level the app said it checked the last reply at (`param_check` beside `ok`).
    echoed: Option<ParamCheck>,
    /// The design's revisions around the last command, as its reply said them.
    revisions: Revisions,
}

#[derive(Clone, Copy, Default)]
struct OptionalCapabilities {
    plugin_tools: bool,
    body_labels: bool,
    /// `ui.render` takes `isolate`, `hide` and `opacity` for that one picture.
    picture_shown: bool,
    /// `ui.render` takes `threads`.
    threads: bool,
    /// `ui.render` takes `transparent`.
    transparent: bool,
}

/// Whether `method` with `params` is a lightweight metadata/status read-only query that may run on
/// the same connection without waiting behind an earlier pending request. Matches
/// `SolidCraft::is_read_only` on the control server; design-content inspections (`document.inspect`,
/// `inspect.measure`, etc.) still wait for an earlier request on the same connection and only run
/// concurrently when dispatched over a separate `server::side_call` connection.
pub(crate) fn is_read_only_query(method: &str, params: &Value) -> bool {
    match method {
        "document.revision" | "document.selection" | "mcp.options" => true,
        "engine.execute" | "command" => params
            .get("command")
            .or_else(|| params.get("id"))
            .and_then(Value::as_str)
            .is_some_and(|c| matches!(c, "document.list" | "document.revision" | "document.selection" | "engine.commands" | "engine.describe")),
        "ui.documents" => params.get("action").is_none_or(|a| a.is_null() || a.as_str() == Some("list")),
        _ => false,
    }
}

/// A long wait for a request still running, on stderr.
fn note(message: &str) {
    solidcraft_engine::note!("solidcraft-mcp: {message}");
}

impl Remote {
    /// Connect to the app at `addr`, with its control token found the usual way
    /// (`SOLIDCRAFT_CONTROL_TOKEN`, else the app's token file for that port).
    pub fn connect(addr: &str) -> std::io::Result<Self> {
        Self::connect_with_token(addr, None)
    }

    /// [`Remote::connect`] with the token given (`--token`); `None` finds it the usual way.
    pub fn connect_with_token(addr: &str, token: Option<&str>) -> std::io::Result<Self> {
        let mut r = Self::new(addr, token);
        r.conn.connect()?;
        Ok(r)
    }

    /// The port this bridge calls.
    pub(crate) fn port(&self) -> u16 {
        self.conn.port()
    }

    /// The control address (`host:port`) this bridge calls.
    pub(crate) fn addr(&self) -> &str {
        self.conn.addr()
    }

    /// A bridge to the app at `addr` that connects when a call needs it: an MCP server started
    /// before the app keeps its tools, and they reach the app once it runs.
    pub fn new(addr: &str, token: Option<&str>) -> Self {
        Self {
            conn: Connection::new(solidcraft_engine::control_auth::APP, addr, token).with_client_name("solidcraft-mcp").with_progress(note),
            cancel_target_owner: None,
            param_check: ParamCheck::Off,
            app_checks: None,
            optional_capabilities: None,
            echoed: None,
            revisions: Revisions::NoReply,
        }
    }

    /// Check calls against their commands' contracts at `level` (`--param-check`): an app that
    /// checks a request's own level is sent it, and an older one gets only the calls that pass.
    pub fn with_param_check(mut self, level: ParamCheck) -> Self {
        self.param_check = level;
        self
    }

    /// Shorter waits for requests still running (tests).
    #[cfg(test)]
    pub(crate) fn set_waits(&mut self, waits: Waits) {
        self.conn.set_waits(waits);
    }

    /// Look the app's address up with `resolve` (tests: a remapped `localhost`).
    #[cfg(test)]
    pub(crate) fn set_resolver(&mut self, resolve: fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>>) {
        self.conn.set_resolver(resolve);
    }

    /// Shorter progress interval for tests verifying `control.pending` progress notifications.
    #[cfg(test)]
    pub(crate) fn set_progress_interval(&mut self, interval: Duration) {
        self.conn.set_progress_interval(interval);
    }

    /// Send `control.cancel` immediately on a fresh side-channel connection (out-of-band MCP
    /// `notifications/cancelled`). Unlike [`Backend::call`] for `control.cancel`, this connects
    /// first because a side channel starts unconnected.
    pub(crate) fn cancel_side_channel(&mut self) -> Result<Value, String> {
        let mut params = json!({});
        if let Some(owner) = &self.cancel_target_owner {
            params["owner"] = json!(owner);
        }
        self.conn.quick("control.cancel", Self::scoped(params), OPTIONS_TIMEOUT).map_err(Into::into)
    }

    /// See whether the app is there now (`new` does not); the error says why not. The connection
    /// doesn't stay open: the app closes one that shows no token within a few seconds, and the
    /// first call may be long away. That call connects again.
    pub fn try_connect(&mut self) -> std::io::Result<()> {
        self.conn.try_connect()
    }

    /// `params` with the agent's folders: the app confines the files a request reaches to them
    /// (control.rs), and to the folders it opened or saved a design in, which count as its open
    /// design's.
    fn scoped(params: Value) -> Value {
        let mut params = params;
        if let (Some(scope), Some(o)) = (solidcraft_engine::io::vfs::current_scope(), params.as_object_mut()) {
            o.insert("allow_paths".into(), json!(scope.roots().iter().map(|r| r.to_string_lossy()).collect::<Vec<_>>()));
            if !scope.design_roots().is_empty() {
                o.insert("design_folders".into(), json!(scope.design_roots().iter().map(|r| r.to_string_lossy()).collect::<Vec<_>>()));
            }
            if scope.follows_open_design() {
                o.insert("allow_open_design".into(), json!(true));
            }
        }
        params
    }

    /// `method` sent to the app as the shared client sends a request: named and with its effect
    /// for messages, `engine.batch` never sent twice (#743), and the level the app checked the
    /// reply at kept.
    fn call_once(&mut self, method: &str, params: Value, retry_busy: bool) -> Result<Value, String> {
        self.call_once_raw(method, params, retry_busy).map_err(Into::into)
    }

    fn call_once_raw(&mut self, method: &str, params: Value, retry_busy: bool) -> Result<Value, CallError> {
        self.echoed = None;
        self.revisions = Revisions::NoReply;
        let body_labels = method == "ui.render" && params.get("labels").and_then(Value::as_str) == Some("bodies");
        if body_labels && !self.optional_capabilities()?.body_labels {
            return Err(CallError::Refused(super::BODY_LABELS_NOT_ADVERTISED.into()));
        }
        // An older app ignores them and would draw what the design shows.
        let picture_shown = method == "ui.render" && solidcraft_engine::view::picture_shown_asked(&params);
        if picture_shown && !self.optional_capabilities()?.picture_shown {
            return Err(CallError::Refused(super::PICTURE_SHOWN_NOT_ADVERTISED.into()));
        }
        // An older app ignores `threads` and draws the marks, so only leaving them out needs it.
        let no_threads = method == "ui.render" && params.get("threads").and_then(Value::as_bool) == Some(false);
        if no_threads && !self.optional_capabilities()?.threads {
            return Err(CallError::Refused(super::THREADS_NOT_ADVERTISED.into()));
        }
        // An older app ignores it and would answer with a background.
        let transparent = method == "ui.render" && params.get("transparent") == Some(&Value::Bool(true));
        if transparent && !self.optional_capabilities()?.transparent {
            return Err(CallError::Refused(super::TRANSPARENT_NOT_ADVERTISED.into()));
        }
        let read_timeout = (method == "assistant.wait").then(|| {
            let wait_ms = params.get("timeout_ms").and_then(Value::as_u64).unwrap_or(DEFAULT_ASSISTANT_WAIT_MS).min(MAX_ASSISTANT_WAIT_MS);
            Duration::from_millis(wait_ms.saturating_add(ASSISTANT_WAIT_MARGIN_MS))
        });
        let read_only = is_read_only_query(method, &params);
        let request = Request {
            method: method.to_string(),
            what: control_pending::describe(method, &params),
            effect: control_pending::effect(method, &params),
            // A lost close/new reply must not close another tab or open a second one; a lost
            // `assistant.send` reply must not send the same prompt to the Assistant twice, a lost
            // `assistant.send_now` reply must not interrupt a later turn or flush later messages,
            // a lost `assistant.stop` reply must not cancel a later turn, and a lost
            // `assistant.reset` reply must not wipe a later conversation.
            once: method == "engine.batch"
                || method == "app.quit"
                || method == "assistant.send"
                || method == "assistant.send_now"
                || method == "assistant.stop"
                || method == "assistant.reset"
                || (method == "ui.documents" && params.get("action").and_then(Value::as_str).is_some()),
            read_only,
            params: Self::scoped(params),
        };
        // Sent on the connection whose app said it takes them, never on a new one to another app.
        let reply = if body_labels || picture_shown || no_threads || transparent {
            self.conn.exchange_on_current(request, retry_busy)?
        } else {
            self.conn.exchange_with_timeout(request, retry_busy, read_timeout)?
        };
        // Every connection the app serves is taken (#10967): it ran nothing and closed this one.
        if reply.get("error").and_then(Value::as_str) == Some(solidcraft_control::auth::TOO_MANY_CONNECTIONS) {
            self.conn.disconnect();
            // Sent twice, its first run may still be changing the design.
            if !self.conn.resent() {
                self.revisions = Revisions::Unsaid;
            }
            return Err(CallError::Refused(format_too_many_connections(self.conn.addr(), &reply)));
        }
        self.echoed = echoed(&reply);
        let out = self.conn.outcome(&reply);
        self.revisions = match &out {
            Ok(_) | Err(CallError::Refused(_)) => revisions(&reply, self.conn.resent()),
            Err(_) => Revisions::NoReply,
        };
        out
    }
}

/// What is wrong with `params` for `id` by this server's contracts, as messages; none when it has
/// no contract for `id` (the app may have commands this server lacks).
fn contract_issues(id: &str, params: &Value) -> Vec<String> {
    solidcraft_engine::schema::issues(id, params).into_iter().map(|i| i.message).collect()
}

/// Give `reply` `issues` as its `param_warnings`, as a headless session at the warn level does; a
/// reply that has its own (an app that checked the call itself) keeps those.
fn add_param_warnings(reply: &mut Value, issues: Vec<String>) {
    if !issues.is_empty()
        && let Some(o) = reply.as_object_mut()
    {
        o.entry("param_warnings").or_insert_with(|| json!(issues));
    }
}

impl Remote {
    /// Whether the app checks a request's `param_check` itself (#9184): asked once per
    /// connection with `control.capabilities`, which lists the levels it takes; an older app
    /// answers "unknown method". Any other answer (no app, a busy one) is asked again next time.
    fn app_checks(&mut self) -> bool {
        if let Some((serial, known)) = self.app_checks
            && self.conn.is_connected()
            && serial == self.conn.serial()
        {
            return known;
        }
        // Sent ahead of settling a request still running on this connection: the app answers
        // `control.capabilities` at once, as `control.running`, without taking that one's reply.
        let reply = self.conn.ask("control.capabilities", Self::scoped(json!({}))).ok();
        let known = match reply.as_ref().map(outcome) {
            Some(Ok(c)) => Some(c["param_check"].as_array().is_some_and(|levels| levels.iter().any(|l| l == self.param_check.name()))),
            Some(Err(e)) if e.starts_with("unknown method") => Some(false),
            _ => None,
        };
        self.app_checks = if self.conn.is_connected() { known.map(|k| (self.conn.serial(), k)) } else { None };
        known.unwrap_or(false)
    }

    /// The reply to a call sent with this bridge's level: at `strict`, one that doesn't say the
    /// app checked it at that level is an error, since the call may have run unchecked; and the
    /// next calls are checked here.
    fn confirmed(&mut self, reply: Result<Value, CallError>) -> Result<Value, CallError> {
        let unconfirmed = reply.is_ok() && self.echoed != Some(self.param_check);
        if unconfirmed {
            self.app_checks = Some((self.conn.serial(), false));
        }
        match reply {
            Ok(_) if unconfirmed && self.param_check == ParamCheck::Strict => Err(CallError::Lost(
                "the app did not say it checked this call at --param-check strict, so it may have run unchecked: inspect the design \
                     before sending it again (the next calls are checked here before they are sent)"
                    .into(),
            )),
            other => other,
        }
    }

    /// `params` with this bridge's level as the request's `param_check`, for an app that checks it.
    fn at_level(&self, mut params: Value) -> Value {
        if let Some(o) = params.as_object_mut() {
            o.insert("param_check".into(), json!(self.param_check.name()));
        }
        params
    }

    /// `engine.execute` checked at this bridge's level. An app that checks a request's level is
    /// sent it, and checks against its own commands (its reply must say so, see `confirmed`).
    /// For an older one the check is made here:
    /// `strict` refuses a call that breaks its command's contract without sending it, and `warn`
    /// sends it and adds the issues to the app's reply.
    fn execute_checked(&mut self, params: Value) -> Result<Value, String> {
        // Until it is sent: the last command's are not this one's.
        self.revisions = Revisions::Unsaid;
        if let Some(id) = step_command(&params).filter(|id| solidcraft_engine::panels::commands::is_command(id)) {
            let empty = json!({});
            solidcraft_engine::panels::commands::parse_command(id, params.get("params").filter(|p| !p.is_null()).unwrap_or(&empty))
                .map_err(solidcraft_engine::panels::commands::error_text)?;
        }
        if self.app_checks() {
            let params = self.at_level(params);
            let reply = self.call_once_raw("engine.execute", params, true);
            return self.confirmed(reply).map_err(Into::into);
        }
        let id = params.get("command").and_then(Value::as_str).unwrap_or_default();
        let issues = contract_issues(id, params.get("params").unwrap_or(&Value::Null));
        if self.param_check == ParamCheck::Strict
            && let Some(first) = issues.first()
        {
            return Err(solidcraft_engine::params::bad(id, first.as_str()).to_string());
        }
        let mut reply = self.call_once("engine.execute", params, true)?;
        add_param_warnings(&mut reply, issues);
        Ok(reply)
    }

    /// `engine.batch` checked at this bridge's level, as `execute_checked` checks a call: by an
    /// app that checks a request's level, else here, where `strict` refuses a batch with a step
    /// that breaks its command's contract before anything is sent, as the app would refuse it
    /// unrun, and `warn` adds each step's issues to its result.
    fn batch_checked(&mut self, params: Value) -> Result<Value, String> {
        self.batch_checked_raw(params).map_err(Into::into)
    }

    fn batch_checked_raw(&mut self, params: Value) -> Result<Value, CallError> {
        if self.app_checks() {
            let params = self.at_level(params);
            let reply = self.call_once_raw("engine.batch", params, true);
            return self.confirmed(reply);
        }
        let steps = params.get("commands").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        if self.param_check == ParamCheck::Strict {
            if let Some(refusal) = solidcraft_engine::batch_preflight::contracts(steps) {
                return Ok(refusal.reply(steps.len(), params.get("rollback").and_then(Value::as_bool).unwrap_or(true)));
            }
            return self.call_once_raw("engine.batch", params, true);
        }
        let issues: Vec<Vec<String>> = steps
            .iter()
            .map(|step| {
                let id = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).unwrap_or_default();
                contract_issues(id, step.get("params").unwrap_or(&Value::Null))
            })
            .collect();
        let mut reply = self.call_once_raw("engine.batch", params, true)?;
        if let Some(results) = reply.get_mut("results").and_then(Value::as_array_mut) {
            for (result, issues) in results.iter_mut().zip(issues) {
                add_param_warnings(result, issues);
            }
        }
        Ok(reply)
    }
    fn optional_capabilities(&mut self) -> Result<OptionalCapabilities, CallError> {
        if let Some((serial, capabilities)) = self.optional_capabilities
            && self.conn.is_connected()
            && serial == self.conn.serial()
        {
            return Ok(capabilities);
        }
        self.read_optional_capabilities()
    }

    fn read_optional_capabilities(&mut self) -> Result<OptionalCapabilities, CallError> {
        let reply = self.conn.ask("control.capabilities", Self::scoped(json!({})))?;
        let capabilities = match self.conn.outcome(&reply) {
            Ok(c) => OptionalCapabilities {
                plugin_tools: c["plugin_tools"] == true,
                body_labels: c["screenshot_labels"].as_array().is_some_and(|labels| labels.iter().any(|label| label == "bodies")),
                picture_shown: c["screenshot_shown"]
                    .as_array()
                    .is_some_and(|keys| solidcraft_engine::view::PICTURE_SHOWN_KEYS.iter().all(|k| keys.iter().any(|key| key == k))),
                threads: c["screenshot_threads"] == true,
                transparent: c["screenshot_transparent"] == true,
            },
            Err(CallError::Refused(e)) if e.starts_with("unknown method") => OptionalCapabilities::default(),
            Err(e) => return Err(e),
        };
        self.optional_capabilities = self.conn.is_connected().then(|| (self.conn.serial(), capabilities));
        Ok(capabilities)
    }

    fn check_body_labels(&mut self) -> Result<bool, CallError> {
        // Refresh even a cached answer. The app might have quit since the last shot, and
        // this status read is safe to repeat after an idle connection closed.
        let capabilities = match self.read_optional_capabilities() {
            Err(CallError::Lost(_)) if !self.conn.is_connected() => self.read_optional_capabilities()?,
            reply => reply?,
        };
        Ok(capabilities.body_labels)
    }
}

impl Backend for Remote {
    fn supports_plugin_tools(&mut self) -> bool {
        self.optional_capabilities().is_ok_and(|c| c.plugin_tools)
    }
    fn supports_body_labels(&mut self) -> Result<bool, String> {
        self.check_body_labels().map_err(Into::into)
    }
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "control.pending" => Ok(self.conn.pending()),
            "engine.execute" if self.param_check != ParamCheck::Off => self.execute_checked(params),
            "engine.batch" if self.param_check != ParamCheck::Off => self.batch_checked(params),
            "engine.script" if self.param_check != ParamCheck::Off => self.call_once(method, self.at_level(params), true),
            // Not behind the request it cancels, as other calls are.
            "control.cancel" => Ok(self.conn.cancel(Self::scoped(params))?),
            _ => self.call_once(method, params, true),
        }
    }
    fn call_batch(&mut self, params: Value) -> Result<Value, BatchCallError> {
        let out = if self.param_check != ParamCheck::Off { self.batch_checked_raw(params) } else { self.call_once_raw("engine.batch", params, true) };
        out.map_err(|e| match e {
            CallError::Refused(m) | CallError::NotRunning(m) | CallError::StillRunning(m) => BatchCallError::AppRefused(m),
            CallError::Lost(m) | CallError::BadReply(m) => BatchCallError::Transport(m),
        })
    }
    fn last_revisions(&self) -> Revisions {
        self.revisions
    }
    fn param_check(&self) -> ParamCheck {
        self.param_check
    }
    fn has_ui(&self) -> bool {
        true
    }
    /// The same app with this bridge's token, not yet connected: it connects when asked.
    fn side_channel(&self) -> Option<Remote> {
        let mut r = Remote::new(self.conn.addr(), self.conn.explicit_token()).with_param_check(self.param_check);
        r.cancel_target_owner = Some(self.conn.owner().to_string());
        Some(r)
    }
    fn set_progress(&mut self, progress: Option<ProgressReporter>) {
        let sink = progress.map(|reporter| {
            Arc::new(move |update: &WaitProgress| {
                reporter.report(update.progress as f64, update.total.map(|t| t as f64), Some(&update.message));
            }) as Arc<dyn Fn(&WaitProgress) + Send + Sync>
        });
        self.conn.set_progress_sink(sink);
    }
    fn set_cancel_flag(&mut self, cancel: Option<Arc<AtomicBool>>) {
        self.conn.set_cancel_flag(cancel);
    }
    fn design_state(&mut self) -> Option<DesignState> {
        let reply = self.conn.quick("document.revision", Self::scoped(json!({})), REVISION_TIMEOUT).ok()?;
        DesignState::from_revision_reply(&reply)
    }
    fn design_state_of(&mut self, document: &Value) -> Option<DesignState> {
        let reply = self.conn.quick("document.revision", Self::scoped(json!({"document": document})), REVISION_TIMEOUT).ok()?;
        DesignState::from_revision_reply(&reply)
    }
    fn subscribe_changes(&mut self, on_event: Box<dyn FnMut(ChangeEvent) + Send>) -> SubscribeOutcome {
        subscribe_control_stream(&self.conn, on_event)
    }
    fn disconnect(&mut self) {
        self.conn.disconnect();
    }
    fn app_options(&mut self) -> Result<Option<Value>, String> {
        // This runs on the serve loop before a tool call, so it never waits: not behind a request
        // still running (ask again on a later call), and one try with no retry, because a retry
        // reconnects with READ_TIMEOUT and could block for minutes.
        match self.conn.quick("mcp.options", Self::scoped(json!({})), OPTIONS_TIMEOUT) {
            Ok(v) => Ok(Some(v)),
            // An app from before the setting (its agent chat refuses methods it doesn't know):
            // the server's own options decide.
            Err(CallError::Refused(e)) if e.starts_with("unknown method") || e.contains("is not available in the agent chat") => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn describe(&self) -> String {
        if self.conn.is_connected() {
            format!("connected to the SolidCraft app at {} (the user watches the viewport)", self.conn.addr())
        } else {
            // Still "connected to the SolidCraft app": the skills tell bridged from headless by it.
            format!(
                "connected to the SolidCraft app at {} once it runs (the user watches the viewport). It was not running \
                 when this server started; until it is (`solidcraft --control {}`), tool calls say so",
                self.conn.addr(),
                self.conn.port()
            )
        }
    }
}

/// Keeps a `control.subscribe` socket and reader thread alive until dropped, then shuts the
/// socket down so the blocking reader exits promptly.
struct SubscriptionGuard {
    stop: Arc<AtomicBool>,
    socket: TcpStream,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.socket.shutdown(Shutdown::Both);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn parse_subscription_event(msg: &Value) -> Option<ChangeEvent> {
    let event = msg.get("event").and_then(Value::as_str)?;
    match event {
        "design.changed" => DesignState::from_revision_reply(msg.get("params")?).map(ChangeEvent::Changed),
        "events.dropped" => Some(ChangeEvent::Resync),
        _ => None,
    }
}

/// Human-readable refusal when the app has no free control connection slot, naming the clients
/// holding the current seats when the app reports them (#32652).
fn format_too_many_connections(addr: &str, reply: &Value) -> String {
    let base = format!(
        "the SolidCraft app at {addr} {}: it is serving as many connections as it takes (each \
         MCP server, CLI run or script connected to it holds one)",
        super::REFUSED_UNRUN
    );
    let Some(clients) = reply.get("clients").and_then(Value::as_array).filter(|list| !list.is_empty()) else {
        return format!("{base}. Close one of them, or send the call again once one has ended");
    };
    let listed: Vec<String> = clients
        .iter()
        .take(16)
        .map(|entry| {
            let name = entry.get("client").and_then(Value::as_str).unwrap_or("client");
            let mut details = Vec::new();
            if let Some(pid) = entry.get("pid").and_then(Value::as_u64) {
                details.push(format!("PID {pid}"));
            }
            if entry.get("subscribed").and_then(Value::as_bool) == Some(true) {
                details.push("subscribed".into());
            }
            if let Some(idle_s) = entry.get("idle_s").and_then(Value::as_u64) {
                details.push(format!("idle {}", format_idle_seconds(idle_s)));
            }
            if details.is_empty() { name.to_owned() } else { format!("{name} ({})", details.join(", ")) }
        })
        .collect();
    let extra = clients.len().saturating_sub(listed.len());
    let mut summary = listed.join("; ");
    if extra > 0 {
        summary.push_str(&format!("; and {extra} more"));
    }
    format!("{base}. Holding connections ({}): {summary}. Close one of them, or send the call again once one has ended", clients.len())
}

fn format_idle_seconds(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// Open a dedicated `control.subscribe` push connection alongside `conn` so idle MCP servers wait
/// on kernel socket I/O instead of waking the app every 500 ms with `document.revision` polls.
fn subscribe_control_stream(conn: &Connection, mut on_event: Box<dyn FnMut(ChangeEvent) + Send>) -> SubscribeOutcome {
    let Ok(mut stream) = conn.open_stream() else {
        return SubscribeOutcome::Unavailable;
    };
    let _ = stream.set_read_timeout(Some(REVISION_TIMEOUT));
    let mut msg = json!({
        "id": 1,
        "method": "control.subscribe",
        "params": Remote::scoped(json!({})),
        "client": {"pid": std::process::id(), "name": "solidcraft-mcp"},
    });
    if let Some(t) = solidcraft_engine::control_auth::APP.client_token(conn.port(), conn.explicit_token()) {
        msg["token"] = json!(t.token);
    }
    if writeln!(stream, "{msg}").and_then(|()| stream.flush()).is_err() {
        return SubscribeOutcome::Unavailable;
    }
    let Ok(read_stream) = stream.try_clone() else {
        return SubscribeOutcome::Unavailable;
    };
    let mut reader = BufReader::new(read_stream);
    let mut line = String::new();
    let Ok(n) = reader.by_ref().take(MAX_REPLY).read_line(&mut line) else {
        return SubscribeOutcome::Unavailable;
    };
    if n == 0 || !line.ends_with('\n') {
        return SubscribeOutcome::Unavailable;
    }
    let Ok(reply) = serde_json::from_str::<Value>(&line) else {
        return SubscribeOutcome::Unavailable;
    };
    if reply.get("error").and_then(Value::as_str) == Some(solidcraft_control::auth::TOO_MANY_CONNECTIONS) {
        return SubscribeOutcome::Unavailable;
    }
    let initial = match conn.outcome(&reply) {
        Ok(result) => match DesignState::from_revision_reply(&result) {
            Some(state) => state,
            None => return SubscribeOutcome::Unsupported,
        },
        Err(CallError::Refused(e)) if e.starts_with("unknown method") || e.contains("is not available in the agent chat") => {
            return SubscribeOutcome::Unsupported;
        }
        Err(_) => return SubscribeOutcome::Unavailable,
    };
    // Idle push streams block until the next design edit or EOF; remove the handshake read timeout.
    let _ = stream.set_read_timeout(None);
    let _ = reader.get_ref().set_read_timeout(None);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let Ok(thread) = std::thread::Builder::new().name("mcp-control-subscribe".into()).spawn(move || {
        let mut event_line = String::new();
        while !thread_stop.load(Ordering::SeqCst) {
            event_line.clear();
            match reader.by_ref().take(MAX_REPLY).read_line(&mut event_line) {
                Ok(n) if n > 0 && event_line.ends_with('\n') => {
                    let trimmed = event_line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(msg) = serde_json::from_str::<Value>(trimmed)
                        && let Some(ev) = parse_subscription_event(&msg)
                    {
                        on_event(ev);
                    }
                }
                _ => break,
            }
        }
        if !thread_stop.load(Ordering::SeqCst) {
            on_event(ChangeEvent::Closed);
        }
    }) else {
        return SubscribeOutcome::Unavailable;
    };
    SubscribeOutcome::Subscribed { initial: Some(initial), guard: Box::new(SubscriptionGuard { stop, socket: stream, thread: Some(thread) }) }
}

/// `solidcraft-cli mcp` with no `--connect`: a headless session while no app runs, which gives
/// way to the app the moment one is found, as long as the session has no work of its own yet.
/// Once it has, it stays headless (the work is not carried over) and every tool result says so.
pub struct Auto {
    headless: Option<Headless>,
    remote: Option<Remote>,
    /// True once the headless session has created or started its own design/layout work, even if a
    /// subsequent `file.new` clears `doc.features` again (#21377).
    had_work: bool,
    /// The port of the running app, when there is one.
    discover: Box<dyn FnMut() -> Option<u16>>,
    token: Option<String>,
    progress: Option<ProgressReporter>,
    cancel_flag: Option<Arc<AtomicBool>>,
    render_gpu: bool,
}

impl Auto {
    fn headless_notice(&self) -> &'static str {
        // A batch can edit Headless directly before look_for_app updates had_work.
        if self.had_work || self.headless.as_ref().is_some_and(Self::headless_has_work) {
            "This session stays headless to keep the work started here. The user cannot see it in the app"
        } else {
            "The user cannot see this headless session in the app. No SolidCraft control channel was found. \
             To connect, ask the user to open SolidCraft if needed and enable Preferences > Assistant > Agents through MCP > Let AI agents connect. \
             The next call can connect while no work has started here"
        }
    }

    pub fn new(headless: Headless, discover: Box<dyn FnMut() -> Option<u16>>, token: Option<&str>) -> Self {
        let had_work = Self::headless_has_work(&headless);
        Auto {
            headless: Some(headless),
            remote: None,
            had_work,
            discover,
            token: token.map(str::to_owned),
            progress: None,
            cancel_flag: None,
            render_gpu: false,
        }
    }

    pub fn with_render_gpu(mut self, render_gpu: bool) -> Self {
        self.render_gpu = render_gpu;
        self
    }

    fn headless_has_work(h: &Headless) -> bool {
        !h.session.doc.features.is_empty()
            || !h.session.doc.params.is_empty()
            || !h.session.doc.components.is_empty()
            || h.session.path.is_some()
            || !h.panels.as_ref().is_ok_and(|panels| panels.service.inspect().revision == 0 && panels.catalogue.state().user_count() == 0)
    }

    /// Switch to the app when the session is still empty and one is running.
    fn look_for_app(&mut self) {
        if self.had_work {
            return;
        }
        if self.headless.as_ref().is_some_and(Self::headless_has_work) {
            self.had_work = true;
            return;
        }
        if self.headless.is_none() {
            return;
        }
        if let Some(port) = (self.discover)() {
            solidcraft_engine::note!("solidcraft mcp: the SolidCraft app is running now; bridged to 127.0.0.1:{port}");
            if self.render_gpu {
                solidcraft_engine::note!("solidcraft mcp: --render-gpu is ignored while bridged to the running app");
            }
            self.bridge(port);
            self.headless = None;
        }
    }

    /// Bridge to the app at `port`, with this server's token, progress and cancel flag.
    fn bridge(&mut self, port: u16) {
        let level = self.param_check();
        let mut remote = Remote::new(&format!("127.0.0.1:{port}"), self.token.as_deref()).with_param_check(level);
        remote.set_progress(self.progress.clone());
        remote.set_cancel_flag(self.cancel_flag.clone());
        self.remote = Some(remote);
    }

    /// The bridged app stopped listening: when the app is now found on another port (from each
    /// app's own files, as at the first bridge), bridge there instead (#24255). True when it moved.
    fn follow_app(&mut self) -> bool {
        let Some(old) = self.remote.as_ref().map(Remote::port) else { return false };
        match (self.discover)() {
            Some(port) if port != old => {
                solidcraft_engine::note!("solidcraft mcp: the SolidCraft app moved from port {old} to {port}; bridged there");
                self.bridge(port);
                true
            }
            _ => false,
        }
    }
}

impl Backend for Auto {
    /// The session of its own, if it has one, holds the design until the app takes over.
    fn holds_work(&self) -> bool {
        self.headless.as_ref().is_some_and(Backend::holds_work)
    }
    fn batch_backend(&mut self) -> Option<&mut dyn Backend> {
        if self.remote.is_none() {
            self.look_for_app();
        }
        match (&mut self.remote, &mut self.headless) {
            (Some(remote), _) => Some(remote),
            (None, Some(headless)) => Some(headless),
            (None, None) => None,
        }
    }
    fn supports_plugin_tools(&mut self) -> bool {
        if self.remote.is_none() {
            self.look_for_app();
        }
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => r.supports_plugin_tools(),
            (None, Some(h)) => h.supports_plugin_tools(),
            (None, None) => false,
        }
    }
    fn supports_body_labels(&mut self) -> Result<bool, String> {
        if self.remote.is_none() {
            self.look_for_app();
        }
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => match r.check_body_labels() {
                Err(CallError::NotRunning(e)) if self.follow_app() => match &mut self.remote {
                    Some(r) => r.supports_body_labels(),
                    None => Err(e),
                },
                result => result.map_err(Into::into),
            },
            (None, Some(h)) => h.supports_body_labels(),
            (None, None) => Err("no session".into()),
        }
    }
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        if self.remote.is_none() {
            self.look_for_app();
        }
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => {
                // A refused connection sent nothing, so the call can go to the app's new port.
                let out = r.call(method, params.clone());
                match out {
                    Err(e) if e.starts_with(super::NOT_RUNNING) && self.follow_app() => match &mut self.remote {
                        Some(r) => r.call(method, params),
                        None => Err(e),
                    },
                    out => out,
                }
            }
            (None, Some(h)) => {
                let before_token = h.session.design_token();
                let out = h.call(method, params);
                if Self::headless_has_work(h) || h.session.design_token() != before_token {
                    self.had_work = true;
                }
                out
            }
            (None, None) => Err("no session".into()),
        }
    }
    fn call_batch(&mut self, params: Value) -> Result<Value, BatchCallError> {
        if self.remote.is_none() {
            self.look_for_app();
        }
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => {
                let out = r.call_batch(params.clone());
                match out {
                    Err(BatchCallError::AppRefused(ref e)) if e.starts_with(super::NOT_RUNNING) && self.follow_app() => {
                        let e = e.clone();
                        match &mut self.remote {
                            Some(r) => r.call_batch(params),
                            None => Err(BatchCallError::AppRefused(e)),
                        }
                    }
                    other => other,
                }
            }
            (None, Some(h)) => {
                let before_token = h.session.design_token();
                let out = h.call_batch(params);
                if Self::headless_has_work(h) || h.session.design_token() != before_token {
                    self.had_work = true;
                }
                out
            }
            (None, None) => Err(BatchCallError::AppRefused("no session".into())),
        }
    }
    fn has_ui(&self) -> bool {
        self.remote.is_some()
    }
    fn describe(&self) -> String {
        match (&self.remote, &self.headless) {
            (Some(r), _) => r.describe(),
            (None, Some(h)) => format!("{}. {}", h.describe(), self.headless_notice()),
            (None, None) => String::new(),
        }
    }
    fn design_path(&self) -> Option<String> {
        self.headless.as_ref().and_then(Headless::design_path)
    }
    fn in_process(&self) -> bool {
        self.remote.is_none()
    }
    fn step_state(&mut self) -> Option<std::sync::Arc<solidcraft_engine::step_delta::StepState>> {
        match (&self.remote, &mut self.headless) {
            (None, Some(h)) => h.step_state(),
            _ => None,
        }
    }
    fn last_revisions(&self) -> Revisions {
        self.remote.as_ref().map(Remote::last_revisions).unwrap_or_default()
    }
    fn param_check(&self) -> ParamCheck {
        match (&self.remote, &self.headless) {
            (Some(r), _) => r.param_check(),
            (None, Some(h)) => h.param_check(),
            (None, None) => ParamCheck::Off,
        }
    }
    fn app_options(&mut self) -> Result<Option<Value>, String> {
        // The app may have started since: bridge to it first, as a tool call would.
        if self.remote.is_none() {
            self.look_for_app();
        }
        match &mut self.remote {
            Some(r) => r.app_options(),
            // Headless for now: the app may yet start, so ask again on a later call.
            None => Err("no app yet".into()),
        }
    }
    fn side_channel(&self) -> Option<Remote> {
        self.remote.as_ref().and_then(Remote::side_channel)
    }
    fn set_progress(&mut self, progress: Option<ProgressReporter>) {
        self.progress = progress.clone();
        if let Some(r) = &mut self.remote {
            r.set_progress(progress);
        }
    }
    fn set_cancel_flag(&mut self, cancel: Option<Arc<AtomicBool>>) {
        self.cancel_flag = cancel.clone();
        if let Some(r) = &mut self.remote {
            r.set_cancel_flag(cancel);
        }
    }
    fn design_state(&mut self) -> Option<DesignState> {
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => r.design_state(),
            (None, Some(h)) => h.design_state(),
            (None, None) => None,
        }
    }
    fn design_state_of(&mut self, document: &Value) -> Option<DesignState> {
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => r.design_state_of(document),
            (None, Some(h)) => h.design_state_of(document),
            (None, None) => None,
        }
    }
    fn subscribe_changes(&mut self, on_event: Box<dyn FnMut(ChangeEvent) + Send>) -> SubscribeOutcome {
        match &mut self.remote {
            Some(r) => r.subscribe_changes(on_event),
            None => SubscribeOutcome::Unsupported,
        }
    }
    fn disconnect(&mut self) {
        if let Some(r) = &mut self.remote {
            r.disconnect();
        }
    }
    fn take_internal_checkpoint(&mut self) -> Option<u64> {
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => r.take_internal_checkpoint(),
            (None, Some(h)) => h.take_internal_checkpoint(),
            (None, None) => None,
        }
    }
    fn save_camera(&mut self) -> Option<Value> {
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => r.save_camera(),
            (None, Some(h)) => h.save_camera(),
            (None, None) => None,
        }
    }
    fn restore_camera(&mut self, saved: Option<Value>) {
        match (&mut self.remote, &mut self.headless) {
            (Some(r), _) => r.restore_camera(saved),
            (None, Some(h)) => h.restore_camera(saved),
            (None, None) => {}
        }
    }
    fn notice(&self) -> Option<String> {
        self.headless.as_ref().map(|_| format!("{}.", self.headless_notice()))
    }
}
