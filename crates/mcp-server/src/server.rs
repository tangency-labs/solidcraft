//! JSON-RPC 2.0 framing and the MCP lifecycle / tools / resources / prompts / completion methods.

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::content::Contents;
use crate::schema::{check_arguments, check_prompt_arguments, read_quoted_booleans};

/// The newest protocol revision we speak; offered when the client asks for one we don't know.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const SUPPORTED_VERSIONS: &[&str] = &[PROTOCOL_VERSION, "2025-03-26", "2024-11-05"];

pub(crate) const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const RESOURCE_NOT_FOUND: i64 = -32002;

/// Most messages in one JSON-RPC batch.
pub(crate) const MAX_BATCH: usize = 1000;
/// Most suggestions in one `completion/complete` reply (the MCP limit).
const MAX_COMPLETIONS: usize = 100;

/// Valid MCP `RequestId` or `ProgressToken`: a string or an integer (not a float, bool or null).
fn is_token(v: &Value) -> bool {
    matches!(v, Value::String(_)) || matches!(v, Value::Number(n) if n.is_i64() || n.is_u64())
}

/// Parsed MCP `notifications/cancelled` payload (`requestId` and optional `reason`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cancelled {
    pub request_id: Value,
    pub reason: Option<String>,
}

pub(crate) fn cancelled_from_params(params: &Value) -> Option<Cancelled> {
    let request_id = params.get("requestId").filter(|id| is_token(id))?.clone();
    let reason = params.get("reason").and_then(Value::as_str).map(str::to_owned);
    Some(Cancelled { request_id, reason })
}

/// Parse a single newline-delimited JSON-RPC `notifications/cancelled` message, returning its
/// `requestId` and optional `reason`. Returns `None` for requests (messages carrying an `id`),
/// other methods, or notifications without a valid string or integer `requestId`.
pub fn cancelled_notification(line: &str) -> Option<Cancelled> {
    let msg: Value = serde_json::from_str(line.trim()).ok()?;
    let o = msg.as_object()?;
    if o.contains_key("id") || o.get("method").and_then(Value::as_str) != Some("notifications/cancelled") {
        return None;
    }
    cancelled_from_params(o.get("params")?)
}

/// Extract `_meta.progressToken` (string or integer per MCP spec) from request `params`.
pub fn progress_token(params: &Value) -> Option<Value> {
    params.get("_meta").and_then(|meta| meta.get("progressToken")).filter(|t| is_token(t)).cloned()
}

fn progress_number(n: f64) -> Value {
    const MAX_EXACT_INT: f64 = (1u64 << 53) as f64;
    if !n.is_finite() {
        return json!(0);
    }
    if n.fract() == 0.0 && (0.0..=MAX_EXACT_INT).contains(&n) { json!(n as u64) } else { json!(n) }
}

/// Build a standard MCP `notifications/progress` JSON-RPC 2.0 notification.
pub fn progress_notification(token: &Value, progress: f64, total: Option<f64>, message: Option<&str>) -> Value {
    let mut params = serde_json::Map::new();
    params.insert("progressToken".into(), token.clone());
    params.insert("progress".into(), progress_number(progress));
    if let Some(total) = total.filter(|t| t.is_finite()) {
        params.insert("total".into(), progress_number(total));
    }
    if let Some(message) = message.filter(|m| !m.is_empty()) {
        params.insert("message".into(), Value::String(message.to_owned()));
    }
    json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": params})
}

/// Thread-safe helper that emits standard MCP `notifications/progress` JSON-RPC notifications for
/// a request carrying `_meta.progressToken`.
#[derive(Clone)]
pub struct ProgressReporter {
    token: Value,
    emit: Arc<dyn Fn(Value) + Send + Sync>,
    emitted: Arc<AtomicU64>,
}

impl std::fmt::Debug for ProgressReporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgressReporter").field("token", &self.token).field("emitted", &self.count()).finish_non_exhaustive()
    }
}

impl ProgressReporter {
    /// Create a reporter for `token` (string or integer) sending each notification to `emit`.
    /// Returns `None` if `token` is not a valid MCP progress token.
    pub fn new(token: Value, emit: Arc<dyn Fn(Value) + Send + Sync>) -> Option<Self> {
        is_token(&token).then(|| Self { token, emit, emitted: Arc::new(AtomicU64::new(0)) })
    }

    /// The request's `_meta.progressToken`.
    pub fn token(&self) -> &Value {
        &self.token
    }

    /// How many `notifications/progress` messages this reporter has emitted so far.
    pub fn count(&self) -> u64 {
        self.emitted.load(Ordering::Relaxed)
    }

    /// Emit one `notifications/progress` JSON-RPC notification.
    pub fn report(&self, progress: f64, total: Option<f64>, message: Option<&str>) {
        self.emitted.fetch_add(1, Ordering::Relaxed);
        (self.emit)(progress_notification(&self.token, progress, total, message));
    }
}

/// What `completion/complete` asks about: a prompt by its name, or a resource by its URI or URI
/// template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference<'a> {
    Prompt(&'a str),
    Resource(&'a str),
}

/// Why `resources/subscribe` or `resources/unsubscribe` was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// Invalid parameter or session subscription limit reached (`-32602`).
    InvalidParams(String),
    /// No resource matches the requested URI (`-32002`).
    NotFound(String),
    /// Internal server error (`-32603`).
    Internal(String),
}

impl ResourceError {
    fn into_rpc(self) -> (i64, String) {
        match self {
            Self::InvalidParams(message) => (INVALID_PARAMS, message),
            Self::NotFound(message) => (RESOURCE_NOT_FOUND, message),
            Self::Internal(message) => (INTERNAL_ERROR, message),
        }
    }
}

/// An app's tools, served by [`Server`].
pub trait Tools {
    /// What every client is told at `initialize`.
    fn instructions(&self) -> String;
    /// Every tool's definition ([`crate::tool`]), as `tools/list` serves it now.
    fn list(&mut self) -> Vec<Value>;
    /// The current definition of one tool, for checking a call's arguments. Override this when
    /// listing unrelated tools would perform work that this call does not need.
    fn definition(&mut self, name: &str) -> Option<Value> {
        self.list().into_iter().find(|t| t["name"].as_str() == Some(name))
    }
    /// Tool definitions used for unknown-tool suggestions without triggering side-effecting
    /// dynamic lookups (such as remote plugin queries). Defaults to [`Tools::list`].
    fn builtin_definitions(&mut self) -> Vec<Value> {
        self.list()
    }
    /// Run tool `name`. The server calls it right after the [`Tools::definition`] its arguments were
    /// checked against ([`crate::check_arguments`]), so it runs the tool as that listing defined
    /// it. Failures are tool results with `isError: true` ([`crate::text_result`]); it never
    /// panics on hostile arguments.
    fn call(&mut self, name: &str, args: &Value) -> Value;
    /// Run tool `name` with an optional [`ProgressReporter`] when the client supplied
    /// `_meta.progressToken`. Default delegates to [`Tools::call`].
    fn call_with_progress(&mut self, name: &str, args: &Value, progress: Option<&ProgressReporter>) -> Value {
        let _ = progress;
        self.call(name, args)
    }
    /// The next message comes from this HTTP session. Called when a session opens and before each
    /// of its messages, on a server whose clients share these tools
    /// ([`Server::serve_http_listener`]). Default does nothing.
    fn set_session(&mut self, session: &str) {
        let _ = session;
    }
    /// Forget the HTTP sessions that are not `open` any more. Called when a session opens, before
    /// its [`Tools::set_session`]. Default does nothing.
    fn keep_sessions(&mut self, open: &dyn Fn(&str) -> bool) {
        let _ = open;
    }
    /// Called when the client sends `notifications/cancelled` for `request_id` (with an optional
    /// `reason`). Default does nothing.
    fn cancel(&mut self, request_id: &Value, reason: Option<&str>) {
        let _ = (request_id, reason);
    }
    /// The flag of the HTTP request about to be handled, set from another thread when its client
    /// cancels it, so a long call can watch it and end early; `None` once it has been handled.
    /// Default does nothing.
    fn set_cancel_flag(&mut self, flag: Option<Arc<AtomicBool>>) {
        let _ = flag;
    }
    /// The resources `resources/list` serves (MCP `Resource`: uri, name, description, mimeType).
    fn resources(&self) -> Vec<Value> {
        Vec::new()
    }
    /// The resource templates `resources/templates/list` serves (MCP `ResourceTemplate`:
    /// uriTemplate, name, description, mimeType). A URI made from one is read with
    /// [`Tools::read_resource`].
    fn resource_templates(&self) -> Vec<Value> {
        Vec::new()
    }
    /// The contents of resource `uri`: `None` when there is no such resource, `Err` when it could
    /// not be read now.
    fn read_resource(&mut self, uri: &str) -> Option<Result<Contents, String>> {
        let _ = uri;
        None
    }
    /// Whether ending this process now would lose work: a design with changes not saved, a
    /// render still running. Asked after each message; a server holding work is not stopped
    /// unasked ([`stop_when_idle`]). Default: nothing is held.
    fn holds_work(&mut self) -> bool {
        false
    }
    /// Whether this app supports `resources/subscribe` and `resources/unsubscribe`
    /// (`capabilities.resources.subscribe`).
    fn resource_subscribe(&self) -> bool {
        false
    }
    /// Whether this app may send `notifications/resources/list_changed`
    /// (`capabilities.resources.listChanged`).
    fn resource_list_changed(&self) -> bool {
        false
    }
    /// Whether this app may send `notifications/tools/list_changed`
    /// (`capabilities.tools.listChanged`).
    fn tool_list_changed(&self) -> bool {
        false
    }
    /// Whether this app may send `notifications/prompts/list_changed`
    /// (`capabilities.prompts.listChanged`).
    fn prompt_list_changed(&self) -> bool {
        false
    }
    /// Subscribe this session to updates for resource `uri` (`resources/subscribe`). Called only
    /// when [`Tools::resource_subscribe`] is `true` and `uri` is a non-empty string.
    fn subscribe_resource(&mut self, uri: &str) -> Result<(), ResourceError> {
        Err(ResourceError::NotFound(format!("unknown resource `{uri}`")))
    }
    /// Cancel this session's subscription to resource `uri` (`resources/unsubscribe`). Called only
    /// when [`Tools::resource_subscribe`] is `true` and `uri` is a non-empty string.
    fn unsubscribe_resource(&mut self, uri: &str) -> Result<(), ResourceError> {
        Err(ResourceError::NotFound(format!("unknown resource `{uri}`")))
    }
    /// Called when the client sends `notifications/initialized`.
    fn on_initialized(&mut self) {}
    /// Drain any server-to-client JSON-RPC notifications queued since the last drain.
    fn take_notifications(&mut self) -> Vec<Value> {
        Vec::new()
    }
    /// The prompts `prompts/list` serves (MCP `Prompt`: name, title, description, arguments).
    fn prompts(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Prompt `name` filled in with `args` (MCP `GetPromptResult`: description, messages). The
    /// server calls it only for a listed prompt, with `args` checked against that listing: an
    /// object of strings with every required argument and no other. `Err` is an internal error.
    fn get_prompt(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let _ = args;
        Err(format!("prompt `{name}` cannot be filled in"))
    }
    /// What argument `argument` of `reference` could be, given what has been typed (`value`).
    /// Asked only of an app that serves prompts or resource templates; a prompt reference is
    /// always a listed prompt. The reply holds the first 100.
    fn complete(&mut self, reference: Reference<'_>, argument: &str, value: &str) -> Vec<String> {
        let _ = (reference, argument, value);
        Vec::new()
    }
}

/// Who the server says it is at `initialize`, and the longest request line it reads.
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub name: &'static str,
    pub title: &'static str,
    pub version: &'static str,
    /// Longest accepted request line, in bytes; a longer one is refused in bounded space.
    pub max_line: usize,
}

/// What this process's servers are doing, all servers together: the messages they are
/// answering, how many hold work a stop would lose (a design not saved, a render running), and
/// whether the process has agreed to stop ([`stop_when_idle`]). One lock for all three, so a
/// call can't start between the check and the stop.
pub(crate) struct Gate {
    answering: usize,
    holding: usize,
    stopping: bool,
}

impl Gate {
    pub(crate) const fn new() -> Self {
        Gate { answering: 0, holding: 0, stopping: false }
    }

    /// Agree to stop when nothing is answered or held ([`stop_when_idle`]).
    pub(crate) fn stop_when_idle(&mut self) -> bool {
        if self.answering == 0 && self.holding == 0 {
            self.stopping = true;
        }
        self.stopping
    }

    /// Count a message in, unless the process has agreed to stop: then it is refused (false),
    /// and nothing of it runs.
    pub(crate) fn begin(&mut self) -> bool {
        if self.stopping {
            return false;
        }
        self.answering += 1;
        true
    }

    pub(crate) fn end(&mut self) {
        self.answering = self.answering.saturating_sub(1);
    }
}

static GATE: std::sync::Mutex<Gate> = std::sync::Mutex::new(Gate::new());

fn gate() -> std::sync::MutexGuard<'static, Gate> {
    GATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How many messages this process's MCP servers are answering at this moment: 0 while they wait
/// for the next one. `solidcraft-cli mcp` reports it, so that the app, quitting or updating, can
/// tell a server at work from one that only waits (`solidcraft_io::at_work`).
pub fn requests_in_progress() -> usize {
    gate().answering
}

/// How many of this process's servers hold work that ending the process would lose
/// ([`Tools::holds_work`]), as of their last message.
pub fn servers_holding_work() -> usize {
    gate().holding
}

/// Agree to stop if no server is answering a message or holds work: true, and from then on the
/// process is to end (the caller ends it). False, and nothing changes, when one is at work. The
/// check and the agreement are one step, and after it no message starts ([`Gate::begin`]): one
/// that arrives before the process has ended isn't half answered, it is not answered at all, as
/// when the client's own server ends.
pub fn stop_when_idle() -> bool {
    gate().stop_when_idle()
}

/// One message counted as at work ([`requests_in_progress`]) while this lives: a transport takes
/// it when it reads the message and lets it go once the reply is written and flushed, so the
/// process never agrees to stop ([`stop_when_idle`]) with a message read but not answered, or
/// answered but not delivered. [`Server::handle`] takes one of its own too, for transports that
/// hold none.
#[must_use = "the message counts only while its Work lives"]
pub struct Work(());

impl Work {
    /// Count a message in. Once the process has agreed to stop, this never returns: the process
    /// ends in a moment, and the message is not started rather than cut off.
    pub fn begin() -> Self {
        if !gate().begin() {
            loop {
                std::thread::park();
            }
        }
        Work(())
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        gate().end();
    }
}

/// An MCP server over the app's [`Tools`].
pub struct Server<T: Tools> {
    info: Info,
    tools: T,
    initialized: bool,
    notifier: Option<Arc<dyn Fn(Value) + Send + Sync>>,
    on_cancel: Option<Box<dyn FnMut(&Value, Option<&str>) + Send>>,
    /// Counted in [`Gate::holding`]: its tools held work after the last message.
    holds_work: bool,
}

impl<T: Tools> Drop for Server<T> {
    fn drop(&mut self) {
        if self.holds_work {
            let mut gate = gate();
            gate.holding = gate.holding.saturating_sub(1);
        }
    }
}

pub(crate) fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

/// One message read from a newline-delimited stream by [`read_message`].
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    /// A line to handle ([`Server::handle_line`]), without its newline.
    Line(String),
    /// A line refused unread (too long, not UTF-8): the error reply to send for it.
    Refused(String),
}

/// Read the next line of newline-delimited JSON-RPC from `input`; `None` once it closes. A line
/// longer than `max_line` is consumed in bounded space, so a client cannot exhaust memory by
/// sending an arbitrarily long request without a newline, and an unterminated last line counts.
pub fn read_message(input: &mut impl BufRead, max_line: usize) -> std::io::Result<Option<Incoming>> {
    let mut line = Vec::new();
    let mut oversized = false;
    let mut received = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        let count = chunk.iter().position(|&byte| byte == b'\n').map_or(chunk.len(), |i| i + 1);
        let newline = chunk[count - 1] == b'\n';
        let content_len = count - usize::from(newline);
        if !oversized {
            if line.len().saturating_add(content_len) > max_line {
                oversized = true;
                line.clear();
            } else {
                line.extend_from_slice(&chunk[..content_len]);
            }
        }
        input.consume(count);
        received = true;
        if newline {
            break;
        }
    }
    if !received {
        return Ok(None);
    }
    if oversized {
        return Ok(Some(Incoming::Refused(error(Value::Null, INVALID_REQUEST, "request too large").to_string())));
    }
    Ok(Some(match String::from_utf8(line) {
        Ok(line) => Incoming::Line(line),
        // Not UTF-8: answer with a parse error and keep serving.
        Err(_) => Incoming::Refused(error(Value::Null, PARSE_ERROR, "parse error: input is not UTF-8").to_string()),
    }))
}

/// The JSON-RPC response to request `id`, as [`Server::handle`] sends it.
pub fn response(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// A JSON-RPC 2.0 server-to-client notification (no `id`).
pub fn notification(method: &str, params: Option<Value>) -> Value {
    match params {
        Some(params) => json!({"jsonrpc": "2.0", "method": method, "params": params}),
        None => json!({"jsonrpc": "2.0", "method": method}),
    }
}

fn require_uri(params: &Value) -> Result<&str, (i64, String)> {
    match params.get("uri") {
        Some(Value::String(uri)) if !uri.trim().is_empty() => Ok(uri.as_str()),
        Some(_) => Err((INVALID_PARAMS, "`uri` must be a non-empty string".to_string())),
        None => Err((INVALID_PARAMS, "missing resource `uri`".to_string())),
    }
}

impl<T: Tools> Server<T> {
    pub fn new(info: Info, tools: T) -> Self {
        Self { info, tools, initialized: false, notifier: None, on_cancel: None, holds_work: false }
    }
    /// Install a thread-safe sink for server-to-client notifications (`notifications/progress`).
    pub fn with_notifier(mut self, emit: Arc<dyn Fn(Value) + Send + Sync>) -> Self {
        self.notifier = Some(emit);
        self
    }
    /// Replace or clear the sink for server-to-client notifications (`notifications/progress`).
    pub fn set_notifier(&mut self, emit: Option<Arc<dyn Fn(Value) + Send + Sync>>) {
        self.notifier = emit;
    }
    /// Install a hook invoked when `notifications/cancelled` is handled in-band.
    pub fn with_on_cancel(mut self, handler: impl FnMut(&Value, Option<&str>) + Send + 'static) -> Self {
        self.on_cancel = Some(Box::new(handler));
        self
    }
    pub fn tools(&mut self) -> &mut T {
        &mut self.tools
    }
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }
    /// Drain any server-to-client notifications queued by the app's [`Tools`] since the last drain.
    pub fn take_notifications(&mut self) -> Vec<Value> {
        self.tools.take_notifications()
    }

    /// Serve newline-delimited JSON-RPC until `input` closes. Only protocol messages go to
    /// `output`; diagnostics belong on stderr. Consume oversized lines in bounded space so a
    /// client cannot exhaust memory by sending an arbitrarily long request without a newline.
    pub fn serve(&mut self, mut input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        let buffered = if self.notifier.is_none() {
            let queue: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&queue);
            self.notifier = Some(Arc::new(move |msg| {
                if let Ok(mut q) = sink.lock() {
                    q.push(msg);
                }
            }));
            Some(queue)
        } else {
            None
        };
        let result = (|| -> std::io::Result<()> {
            while let Some(incoming) = read_message(&mut input, self.info.max_line)? {
                // At work from the line read to its reply flushed, a batch's items all together.
                let _work = Work::begin();
                let reply = match incoming {
                    Incoming::Line(line) => self.handle_line(&line),
                    Incoming::Refused(reply) => Some(reply),
                };
                if let Some(queue) = &buffered {
                    let notes = queue.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
                    for note in notes {
                        output.write_all(note.to_string().as_bytes())?;
                        output.write_all(b"\n")?;
                        output.flush()?;
                    }
                }
                if let Some(reply) = reply {
                    output.write_all(reply.as_bytes())?;
                    output.write_all(b"\n")?;
                    output.flush()?;
                }
                for note in self.take_notifications() {
                    let line = note.to_string();
                    output.write_all(line.as_bytes())?;
                    output.write_all(b"\n")?;
                    output.flush()?;
                }
            }
            Ok(())
        })();
        if buffered.is_some() {
            self.notifier = None;
        }
        result
    }

    /// One line in, at most one line out (notifications get no reply).
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        // Check the raw input before trimming: a huge whitespace prefix is still a huge line.
        if line.len() > self.info.max_line {
            return Some(error(Value::Null, INVALID_REQUEST, "request too large").to_string());
        }
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(value) => self.handle_value(value),
            Err(e) => Some(error(Value::Null, PARSE_ERROR, format!("parse error: {e}"))),
        };
        reply.map(|r| r.to_string())
    }

    /// One parsed JSON-RPC message or batch in, at most one JSON-RPC reply out.
    pub(crate) fn handle_value(&mut self, value: Value) -> Option<Value> {
        match value {
            Value::Array(batch) if batch.is_empty() => Some(error(Value::Null, INVALID_REQUEST, "empty batch")),
            Value::Array(batch) if batch.len() > MAX_BATCH => Some(error(Value::Null, INVALID_REQUEST, "batch too large")),
            Value::Array(batch) => {
                let replies: Vec<Value> = batch.into_iter().filter_map(|m| self.handle(m)).collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            msg => self.handle(msg),
        }
    }

    pub fn handle(&mut self, msg: Value) -> Option<Value> {
        let _work = Work::begin();
        let reply = self.answer(msg);
        // Before the message stops counting: what it left behind is known by then.
        self.note_work();
        reply
    }

    /// Count this server in [`Gate::holding`] while its tools hold work.
    fn note_work(&mut self) {
        let holds = self.tools.holds_work();
        if holds != self.holds_work {
            let mut gate = gate();
            gate.holding = if holds { gate.holding + 1 } else { gate.holding.saturating_sub(1) };
            self.holds_work = holds;
        }
    }

    fn answer(&mut self, msg: Value) -> Option<Value> {
        let Value::Object(o) = &msg else { return Some(error(Value::Null, INVALID_REQUEST, "message must be an object")) };
        let id = o.get("id").cloned();
        let Some(method) = o.get("method").and_then(Value::as_str) else {
            // A response to a request of ours (we send none) or junk.
            if o.contains_key("result") || o.contains_key("error") {
                return None;
            }
            return Some(error(id.unwrap_or(Value::Null), INVALID_REQUEST, "missing `method`"));
        };
        let params = o.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = id else {
            match method {
                "notifications/initialized" => {
                    self.initialized = true;
                    self.tools.on_initialized();
                }
                "notifications/cancelled" => {
                    if let Some(c) = cancelled_from_params(&params) {
                        self.tools.cancel(&c.request_id, c.reason.as_deref());
                        if let Some(handler) = self.on_cancel.as_mut() {
                            handler(&c.request_id, c.reason.as_deref());
                        }
                    }
                }
                _ => {}
            }
            return None;
        };
        // MCP: a request id is a string or an integer, never null. Another id is not one the
        // client can match a reply to or cancel, so the request is refused unrun.
        if !is_token(&id) {
            return Some(error(Value::Null, INVALID_REQUEST, "`id` must be a string or an integer"));
        }
        Some(match self.request(method, &params) {
            Ok(r) => response(id, r),
            Err((code, m)) => error(id, code, m),
        })
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSION);
                let version = if SUPPORTED_VERSIONS.contains(&asked) { asked } else { PROTOCOL_VERSION };
                let Info { name, title, version: server_version, .. } = self.info;
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": self.capabilities(),
                    "serverInfo": {"name": name, "title": title, "version": server_version},
                    "instructions": self.tools.instructions(),
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools.list()})),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).ok_or((INVALID_PARAMS, "missing tool `name`".to_string()))?;
                let mut args = match params.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(a) => a.clone(),
                };
                let definition = self.tools.definition(name);
                read_quoted_booleans(definition.as_slice(), name, &mut args);
                let listed;
                let defs = match definition.as_slice() {
                    [] => {
                        listed = self.tools.builtin_definitions();
                        listed.as_slice()
                    }
                    found => found,
                };
                check_arguments(defs, name, &args).map_err(|e| (INVALID_PARAMS, e))?;
                let progress =
                    progress_token(params).and_then(|token| self.notifier.as_ref().and_then(|emit| ProgressReporter::new(token, Arc::clone(emit))));
                Ok(self.tools.call_with_progress(name, &args, progress.as_ref()))
            }
            "resources/list" => Ok(json!({"resources": self.tools.resources()})),
            "resources/templates/list" => Ok(json!({"resourceTemplates": self.tools.resource_templates()})),
            "prompts/list" => Ok(json!({"prompts": self.tools.prompts()})),
            "resources/read" => {
                let uri = require_uri(params)?;
                let contents = self
                    .tools
                    .read_resource(uri)
                    .ok_or_else(|| (RESOURCE_NOT_FOUND, format!("unknown resource `{uri}`")))?
                    .map_err(|e| (INTERNAL_ERROR, e))?;
                Ok(json!({"contents": [contents.block(uri)]}))
            }
            "resources/subscribe" if self.tools.resource_subscribe() => {
                let uri = require_uri(params)?;
                self.tools.subscribe_resource(uri).map_err(ResourceError::into_rpc)?;
                Ok(json!({}))
            }
            "resources/unsubscribe" if self.tools.resource_subscribe() => {
                let uri = require_uri(params)?;
                self.tools.unsubscribe_resource(uri).map_err(ResourceError::into_rpc)?;
                Ok(json!({}))
            }
            "prompts/get" if !self.tools.prompts().is_empty() => {
                let name = params.get("name").and_then(Value::as_str).ok_or((INVALID_PARAMS, "missing prompt `name`".to_string()))?;
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(a) => a.clone(),
                };
                check_prompt_arguments(&self.tools.prompts(), name, &args).map_err(|e| (INVALID_PARAMS, e))?;
                self.tools.get_prompt(name, &args).map_err(|e| (INTERNAL_ERROR, e))
            }
            "completion/complete" if self.completes() => {
                let reference = params.get("ref").unwrap_or(&Value::Null);
                let reference = match (reference.get("type").and_then(Value::as_str), reference.get("name"), reference.get("uri")) {
                    (Some("ref/prompt"), Some(Value::String(name)), _) => {
                        if !self.tools.prompts().iter().any(|p| p["name"] == name.as_str()) {
                            return Err((INVALID_PARAMS, format!("unknown prompt `{name}`")));
                        }
                        Reference::Prompt(name)
                    }
                    (Some("ref/resource"), _, Some(Value::String(uri))) => Reference::Resource(uri),
                    _ => {
                        return Err((
                            INVALID_PARAMS,
                            "`ref` must be a prompt's {type: ref/prompt, name} or a resource's {type: ref/resource, uri}".into(),
                        ));
                    }
                };
                let argument = params.get("argument");
                let (Some(argument), Some(value)) =
                    (argument.and_then(|a| a.get("name")).and_then(Value::as_str), argument.and_then(|a| a.get("value")).and_then(Value::as_str))
                else {
                    return Err((INVALID_PARAMS, "`argument` must have a `name` and a `value`, both strings".into()));
                };
                let filled = match reference {
                    Reference::Resource(uri) => self.filled_template(uri, argument, params.get("context")),
                    Reference::Prompt(_) => None,
                };
                let reference = filled.as_deref().map_or(reference, Reference::Resource);
                let mut values = self.tools.complete(reference, argument, value);
                let total = values.len();
                values.truncate(MAX_COMPLETIONS);
                Ok(json!({"completion": {"values": values, "total": total, "hasMore": total > MAX_COMPLETIONS}}))
            }
            _ => Err((METHOD_NOT_FOUND, format!("method `{method}` not found"))),
        }
    }

    /// Resource template `uri` with the values the client has already chosen for its other
    /// variables (`context.arguments`, MCP 2025-06-18), so `completing` is answered for that
    /// choice. Only a listed template is filled: another URI could name a variable many times
    /// and grow without limit.
    fn filled_template(&self, uri: &str, completing: &str, context: Option<&Value>) -> Option<String> {
        let chosen = context?.get("arguments")?.as_object()?;
        if !self.tools.resource_templates().iter().any(|t| t["uriTemplate"] == uri) {
            return None;
        }
        let mut filled = String::new();
        let mut rest = uri;
        while let Some((head, tail)) = rest.split_once('{') {
            let Some((name, after)) = tail.split_once('}') else { break };
            filled.push_str(head);
            match chosen.get(name).and_then(Value::as_str).filter(|v| name != completing && !v.is_empty()) {
                // One URI component: a `/` in it must not start the next one.
                Some(value) => filled.push_str(&value.replace('%', "%25").replace('/', "%2F")),
                None => {
                    filled.push('{');
                    filled.push_str(name);
                    filled.push('}');
                }
            }
            rest = after;
        }
        filled.push_str(rest);
        Some(filled)
    }

    /// What the server tells a client at `initialize` that it serves: the tools always, and the
    /// rest only when the app has some.
    fn capabilities(&self) -> Value {
        let mut capabilities = json!({"tools": {"listChanged": self.tools.tool_list_changed()}});
        if !self.tools.resources().is_empty() || !self.tools.resource_templates().is_empty() {
            let mut resources = json!({"listChanged": self.tools.resource_list_changed()});
            if self.tools.resource_subscribe() {
                resources["subscribe"] = json!(true);
            }
            capabilities["resources"] = resources;
        }
        if !self.tools.prompts().is_empty() {
            capabilities["prompts"] = json!({"listChanged": self.tools.prompt_list_changed()});
        }
        if self.completes() {
            capabilities["completions"] = json!({});
        }
        capabilities
    }

    /// Whether the app has arguments to complete: those of its prompts and resource templates.
    fn completes(&self) -> bool {
        !self.tools.prompts().is_empty() || !self.tools.resource_templates().is_empty()
    }
}
