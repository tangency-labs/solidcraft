//! The Assistant bridge for an external harness (#23624, stage 3): `assistant.list`,
//! `assistant.read`, `assistant.send` and `assistant.stop` on the control channel, which the MCP
//! tools `assistant_list`, `assistant_read`, `assistant_send` and `assistant_stop` call.
//!
//! A harness (Claude Code, a script) hands small local CAD work to the built-in Assistant of a
//! design tab and reads back what it did: the diff summaries of its turns, its failed tool calls
//! and the design's feature errors. It only ever acts as the person typing could:
//!
//! - The four methods are the desktop app's own: none is an engine command (so no plugin reaches
//!   them) and none is in the chat's gate (`gate::METHODS`), so the Assistant itself can never
//!   list, read, prompt or stop an Assistant, its own or another tab's.
//! - Approvals stay in the window. There is no method to answer a question the Assistant asks, and
//!   a prompt sent here runs under the same mode and policy as one that was typed.
//! - A tab whose design file lies outside the folders the client may use (`vfs::check`) is not
//!   listed and is refused like a tab that does not exist, without naming it.
//! - A prompt goes into the conversation as a message of its own: the message box, its picks and
//!   the files on the next message are the person's, and stay as they are.
//! - Nothing here is published to the watchers of the design (`DocumentWatch`): the answers go to
//!   the one client that asked.

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::io::vfs;

#[cfg(not(target_arch = "wasm32"))]
use super::agents;
use super::backend::ToolStatus;
use super::context::Context as Chips;
use super::{AgentChat, Item, MAX_PENDING, MAX_PROMPT, Pending, State, cancel, cancel_on, shown, start_turn_with_on};
use crate::SolveApp;
use crate::control_params::{AssistantRead, AssistantSend, AssistantStop, IdOrName};

/// Transcript items `assistant.read` returns when `limit` is left out.
const DEFAULT_READ_LIMIT: usize = 100;
/// Most transcript items one `assistant.read` returns.
const MAX_READ_LIMIT: usize = 500;
/// Most changes, failures and feature errors one `assistant.read` lists (the newest).
const MAX_LISTED: usize = 50;
/// Longest text of a message or a tool's output in an answer, in characters.
const MAX_TEXT: usize = 8_000;
/// Longest tool input or output in an answer, in characters.
const MAX_DETAIL: usize = 4_000;

/// A design tab this client may use, as `assistant.list` names it.
struct Tab {
    /// Its place among the tabs.
    index: usize,
    /// It is the shown one.
    active: bool,
    tab_id: u64,
    document_id: String,
    title: String,
    path: Option<String>,
}

/// The Assistant is on (Preferences → AI features) and this is the desktop app.
fn require_shown(app: &SolveApp) -> Result<(), String> {
    if shown(app) { Ok(()) } else { Err("the Assistant is turned off (Preferences → AI features), so `assistant.*` is not available".into()) }
}

/// The tabs this client may use, in order: one whose design file lies outside the folders its
/// request names (`vfs::check`) is left out, as if it were not open.
fn tabs(app: &mut SolveApp) -> Vec<Tab> {
    let from_file = app.preferences.names_from_file;
    let active = app.docs.active;
    let active_tab = app.docs.active_tab();
    (0..app.docs.count())
        .filter_map(|index| {
            let (session, tab_id) = if index == active {
                (&app.session, active_tab)
            } else {
                let slot = app.docs.slot(index)?;
                (&slot.session, slot.tab)
            };
            if session.path.as_deref().is_some_and(|path| vfs::check(path).is_err()) {
                return None;
            }
            Some(Tab {
                index,
                active: index == active,
                tab_id,
                document_id: session.document_id.clone(),
                title: if from_file { session.save_as_name() } else { session.doc.name.clone() },
                path: session.path.clone(),
            })
        })
        .collect()
}

/// The tab `document` names (its document id, tab id, path, then title; the first kind that
/// matches decides), or the shown one. A tab left out of `tabs` is never found, and the error says
/// no more than a tab that is not open would.
fn resolve<'a>(tabs: &'a [Tab], document: Option<&IdOrName>) -> Result<&'a Tab, String> {
    let Some(wanted) = document else {
        return tabs.iter().find(|t| t.active).ok_or_else(|| {
            "the shown design is not one this client may use, so there is no default Assistant tab: name one with `document` (see `assistant.list`)"
                .to_string()
        });
    };
    let key = wanted.key();
    let rules: [&dyn Fn(&Tab) -> bool; 4] =
        [&|t| t.document_id == key, &|t| t.tab_id.to_string() == key, &|t| t.path.as_deref() == Some(key.as_str()), &|t| t.title == key];
    for rule in rules {
        let hits: Vec<&Tab> = tabs.iter().filter(|t| rule(*t)).collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Ok(*one),
            many => {
                return Err(format!("`{}` names {} tabs: name one by its `document` id (see `assistant.list`)", clip(&key, 80), many.len()));
            }
        }
    }
    Err(format!("no Assistant tab matches `{}` (see `assistant.list` for the tabs this client may use)", clip(&key, 80)))
}

/// With the shared conversation (Preferences → Keep one chat across design tabs) only the shown
/// tab holds the Assistant: the others' own conversations are empty and not theirs to read or
/// start.
fn own_chat(app: &SolveApp, tab: &Tab, method: &str) -> Result<(), String> {
    if app.preferences.agent_shared_session && !tab.active {
        return Err(format!(
            "{method}: Keep one chat across design tabs is on, so the Assistant belongs to the shown tab only: show that tab first, or leave `document` out"
        ));
    }
    Ok(())
}

/// Run `f` on the conversation and the design of `tab`, the shown one or a tab behind it.
fn with_chat<T>(app: &mut SolveApp, tab: &Tab, f: impl FnOnce(&mut AgentChat, &mut Session) -> T) -> Option<T> {
    if tab.active {
        Some(f(&mut app.agent_chat, &mut app.session))
    } else {
        app.docs.slot_mut(tab.index).map(|slot| f(&mut slot.agent_chat, &mut slot.session))
    }
}

fn gone() -> String {
    "the design tab was closed meanwhile".into()
}

fn put(out: &mut Value, key: &str, value: Value) {
    if let Some(o) = out.as_object_mut() {
        o.insert(key.into(), value);
    }
}

/// `text` cut to `max` characters, with an ellipsis when something was left out.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push('…');
    cut
}

/// `value` as it is, or as text cut to [`MAX_DETAIL`] characters when it is long.
fn bounded(value: &Value) -> Value {
    match serde_json::to_string(value) {
        Ok(text) if text.chars().count() > MAX_DETAIL => Value::String(clip(&text, MAX_DETAIL)),
        _ => value.clone(),
    }
}

/// A tab and the state of its Assistant.
fn info(chat: &AgentChat, session: &mut Session, tab: &Tab, shared: bool) -> Value {
    let own = tab.active || !shared;
    let state = if own { chat.state() } else { State::Off };
    json!({
        "document": tab.document_id,
        "document_id": tab.document_id,
        "tab_id": tab.tab_id,
        "title": tab.title,
        "path": tab.path,
        "active": tab.active,
        "connected": own && chat.backend.is_some() && state.running(),
        "running": state == State::Busy,
        "state": state.id(),
        "queued": if own { chat.pending.len() + usize::from(chat.queued.is_some()) } else { 0 },
        "waiting_approvals_count": if own { chat.waiting() } else { 0 },
        "revision": session.design_revision(),
        "shared_session": shared,
    })
}

/// `assistant.list`: the tabs this client may use, each with the state of its Assistant.
pub(crate) fn list(app: &mut SolveApp) -> Result<Value, String> {
    require_shown(app)?;
    let shared = app.preferences.agent_shared_session;
    let tabs = tabs(app);
    let listed: Vec<Value> = tabs.iter().filter_map(|tab| with_chat(app, tab, |chat, session| info(chat, session, tab, shared))).collect();
    Ok(json!({"tabs": listed, "shared_session": shared}))
}

fn status_name(status: Option<ToolStatus>) -> Value {
    match status {
        Some(ToolStatus::Pending) => json!("pending"),
        Some(ToolStatus::InProgress) => json!("in_progress"),
        Some(ToolStatus::Completed) => json!("completed"),
        Some(ToolStatus::Failed) => json!("failed"),
        None => Value::Null,
    }
}

/// One transcript item for a client: what it says, cut to a size that fits an answer.
fn item_json(index: usize, item: &Item) -> Value {
    match item {
        Item::User { text, files, .. } => json!({"index": index, "kind": "user", "text": clip(text, MAX_TEXT), "files": files}),
        Item::Agent { thought, text } => json!({"index": index, "kind": "agent", "thought": thought, "text": clip(text, MAX_TEXT)}),
        Item::Tool { id, title, kind, status, input, output } => json!({
            "index": index,
            "kind": "tool",
            "id": id,
            "title": clip(title, 200),
            "tool_kind": kind,
            "status": status_name(*status),
            "input": input.as_ref().map(bounded),
            "output": output.as_deref().map(|o| clip(o, MAX_DETAIL)),
        }),
        Item::Plan(steps) => {
            let steps: Vec<Value> = steps.iter().map(|(step, status)| json!({"step": clip(step, 300), "status": status})).collect();
            json!({"index": index, "kind": "plan", "steps": steps})
        }
        Item::Permission { title, answer, .. } => json!({"index": index, "kind": "permission", "title": clip(title, 300), "answer": answer}),
        Item::Approval { title, answer, .. } => json!({"index": index, "kind": "approval", "title": clip(title, 300), "answer": answer}),
        Item::Changes { steps, summary, features, undone, .. } => {
            json!({"index": index, "kind": "changes", "steps": steps, "summary": summary, "features": features, "undone": undone})
        }
        Item::Notice { text, error } => json!({"index": index, "kind": "notice", "text": clip(text, MAX_TEXT), "error": error}),
    }
}

/// A question that still waits for the person: the Assistant's own (`permission`) or a request of
/// its tools that SolidCraft holds (`approval`). Listed to be seen, never to be answered.
fn waiting_json(index: usize, item: &Item) -> Option<Value> {
    match item {
        Item::Approval { id, title, answer: None, .. } => Some(json!({"index": index, "kind": "approval", "id": id, "title": clip(title, 300)})),
        Item::Permission { title, answer: None, .. } => Some(json!({"index": index, "kind": "permission", "title": clip(title, 300)})),
        _ => None,
    }
}

/// The command and the params a tool call was made with, when its input says (`engine.execute`'s
/// `command` and `params`); else the call's title and its whole input.
fn call_of(input: Option<&Value>, title: &str) -> (Value, Value) {
    let Some(input) = input else { return (json!(clip(title, 200)), Value::Null) };
    match input.get("command").or_else(|| input.get("id")).and_then(Value::as_str) {
        Some(command) => (json!(command), bounded(input.get("params").unwrap_or(&Value::Null))),
        None => (json!(clip(title, 200)), bounded(input)),
    }
}

/// A failed tool call or an error notice of the conversation, with the design as `assistant.read`
/// finds it (the revision is the design's now, not when the failure happened).
fn failure_json(index: usize, item: &Item, document_id: &str, revision: u64) -> Option<Value> {
    match item {
        Item::Tool { id, title, status: Some(ToolStatus::Failed), input, output, .. } => {
            let (command, params) = call_of(input.as_ref(), title);
            let error = output.as_deref().filter(|o| !o.trim().is_empty()).unwrap_or(title);
            Some(json!({
                "index": index,
                "source": "tool",
                "tool": id,
                "command": command,
                "params": params,
                "error": clip(error, MAX_DETAIL),
                "document_id": document_id,
                "revision": revision,
            }))
        }
        Item::Notice { text, error: true } => Some(json!({
            "index": index,
            "source": "notice",
            "command": Value::Null,
            "params": Value::Null,
            "error": clip(text, MAX_DETAIL),
            "document_id": document_id,
            "revision": revision,
        })),
        _ => None,
    }
}

/// The newest [`MAX_LISTED`] of `all`.
fn newest(mut all: Vec<Value>) -> Vec<Value> {
    let extra = all.len().saturating_sub(MAX_LISTED);
    all.drain(..extra);
    all
}

/// The features of the design that failed to build now (`session.model.results`).
fn feature_errors(session: &Session) -> Vec<Value> {
    session
        .model
        .results
        .iter()
        .filter_map(|r| {
            let error = r.error.as_deref()?;
            Some(json!({
                "feature": r.id,
                "name": r.name,
                "error": clip(error, MAX_DETAIL),
                "error_code": serde_json::to_value(&r.error_code).unwrap_or(Value::Null),
                "warning": r.warning,
            }))
        })
        .take(MAX_LISTED)
        .collect()
}

/// `assistant.read {document?, since?, limit?}`: the tab's Assistant state, a page of its
/// transcript (`items`, each with its `index`; `next` is the `since` of the following page), the
/// summaries of its turns' changes, what waits for approval, its failed calls and error notices,
/// and the design's current feature errors. `since` also limits `changes` and `failures`.
pub(crate) fn read(app: &mut SolveApp, q: AssistantRead) -> Result<Value, String> {
    require_shown(app)?;
    let shared = app.preferences.agent_shared_session;
    let tabs = tabs(app);
    let tab = resolve(&tabs, q.document.as_ref())?;
    own_chat(app, tab, "assistant.read")?;
    let limit = q.limit.unwrap_or(DEFAULT_READ_LIMIT).clamp(1, MAX_READ_LIMIT);
    let since = q.since;
    with_chat(app, tab, |chat, session| {
        let mut out = info(chat, session, tab, shared);
        let total = chat.items.len();
        let start = since.map_or_else(|| total.saturating_sub(limit), |s| s.min(total));
        let end = start.saturating_add(limit).min(total);
        let from = since.unwrap_or(0).min(total);
        let document_id = session.document_id.clone();
        let revision = session.design_revision();
        let items: Vec<Value> = chat.items.iter().enumerate().skip(start).take(end - start).map(|(n, i)| item_json(n, i)).collect();
        let changes: Vec<Value> =
            chat.items.iter().enumerate().skip(from).filter(|(_, i)| matches!(i, Item::Changes { .. })).map(|(n, i)| item_json(n, i)).collect();
        let waiting: Vec<Value> = chat.items.iter().enumerate().filter_map(|(n, i)| waiting_json(n, i)).collect();
        let failures: Vec<Value> = chat.items.iter().enumerate().skip(from).filter_map(|(n, i)| failure_json(n, i, &document_id, revision)).collect();
        put(&mut out, "total", json!(total));
        put(&mut out, "since", json!(start));
        put(&mut out, "next", json!(end));
        put(&mut out, "has_more", json!(end < total));
        put(&mut out, "items", json!(items));
        put(&mut out, "changes", json!(newest(changes)));
        put(&mut out, "waiting_approvals", json!(waiting));
        put(&mut out, "failures", json!(newest(failures)));
        put(&mut out, "feature_errors", json!(feature_errors(session)));
        out
    })
    .ok_or_else(gone)
}

/// What sending a prompt to a conversation does next.
enum Plan {
    /// The Assistant is ready: its turn starts now.
    Start,
    /// It is working: the prompt waits in the queue, which goes as one message when the turn ends.
    Pending,
    /// It is starting: the prompt goes when it is ready.
    Hold,
    /// It is not running: it starts, and the prompt goes when it is ready.
    Connect,
}

fn plan(chat: &AgentChat) -> Result<Plan, String> {
    let waiting = || "another message already waits for the Assistant to start".to_string();
    match chat.state() {
        State::Busy if chat.pending.len() >= MAX_PENDING => Err(format!("the Assistant's queue is full ({MAX_PENDING} messages)")),
        State::Busy => Ok(Plan::Pending),
        State::Ready if !chat.pending.is_empty() => {
            Err("the person using SolidCraft left messages waiting in this Assistant: they send or clear them first".into())
        }
        State::Ready => Ok(Plan::Start),
        State::Starting | State::Off | State::Exited | State::Failed if chat.queued.is_some() => Err(waiting()),
        State::Starting => Ok(Plan::Hold),
        State::NeedsAuth => Err("the Assistant needs the person using SolidCraft to sign in first".into()),
        State::Off | State::Exited | State::Failed => Ok(Plan::Connect),
    }
}

/// Put `text` in the conversation as `plan` says, as the person's own message would go, but with
/// nothing of the message box: no picks, no selection, no files. The place of its item.
fn place(chat: &mut AgentChat, session: &Session, plan: &Plan, text: String) -> Option<usize> {
    if matches!(plan, Plan::Pending) {
        chat.pending.push(Pending { text, image: false, context: Chips::default(), files: Vec::new() });
        return None;
    }
    chat.push(Item::User { text: text.clone(), image: false, pictures: Vec::new(), context: Chips::default(), files: Vec::new() });
    chat.chips_version += 1;
    let at = chat.items.len().checked_sub(1);
    if matches!(plan, Plan::Start) {
        start_turn_with_on(chat, session, text, false, at, Vec::new(), None, None);
    } else {
        chat.queued = Some((text, false, at, Vec::new()));
    }
    at
}

/// Take the message at `at` out of the conversation, when it is still there.
fn drop_message(chat: &mut AgentChat, at: Option<usize>) {
    if let Some(at) = at
        && matches!(chat.items.get(at), Some(Item::User { .. }))
    {
        chat.remove_item(at);
        chat.chips_version += 1;
    }
}

/// The Assistant could not start: take the prompt back (nothing was sent) and say why, in the
/// words the conversation has for it.
fn retract_if_failed(chat: &mut AgentChat, at: Option<usize>) -> Result<(), String> {
    if chat.state() != State::Failed {
        return Ok(());
    }
    chat.queued = None;
    drop_message(chat, at);
    let why = chat
        .items
        .iter()
        .rev()
        .find_map(|i| match i {
            Item::Notice { text, error: true } => Some(clip(text, 300)),
            _ => None,
        })
        .unwrap_or_default();
    Err(format!("the Assistant could not start, so nothing was sent: {why}"))
}

#[cfg(not(target_arch = "wasm32"))]
fn connect_active(app: &mut SolveApp, ctx: &egui::Context) {
    super::connect(app, ctx);
}

#[cfg(target_arch = "wasm32")]
fn connect_active(_app: &mut SolveApp, _ctx: &egui::Context) {}

/// Start the agent of a tab behind the shown one, as the shown tab's Connect does: the agent that
/// tab's conversation picked (else the default), on an endpoint of its own for its tools.
#[cfg(not(target_arch = "wasm32"))]
fn connect_background(app: &mut SolveApp, index: usize, ctx: &egui::Context) {
    let entries = agents::entries(app);
    let SolveApp { docs, preferences, services, agent_chat, .. } = app;
    let Some(slot) = docs.slot_mut(index) else { return };
    slot.agent_chat.disconnect_document(&mut slot.session, false);
    let entry = agents::pick_entry(&entries, slot.agent_chat.agent_id.as_deref(), &preferences.agent_default);
    // The window's starter makes the endpoint; a hidden tab's own conversation holds none.
    let mut starter = agent_chat.control_starter.take();
    super::connect_on(&mut slot.agent_chat, preferences, services, entry, starter.as_mut(), ctx);
    agent_chat.control_starter = starter;
}

#[cfg(target_arch = "wasm32")]
fn connect_background(_app: &mut SolveApp, _index: usize, _ctx: &egui::Context) {}

/// `assistant.send {prompt, document?}`: send `prompt` to the Assistant of the tab: its turn starts
/// now when it is ready, the prompt queues behind a turn that runs, and an Assistant that is not
/// running is started first. Refused while the person has messages waiting in it, while it needs
/// a sign-in, and for a tab behind the shown one when the conversation is shared.
pub(crate) fn send(app: &mut SolveApp, ctx: &egui::Context, q: AssistantSend) -> Result<Value, String> {
    require_shown(app)?;
    let prompt = q.prompt.trim().to_string();
    if prompt.is_empty() {
        return Err("assistant.send: `prompt` must be a non-empty string".into());
    }
    if prompt.chars().count() > MAX_PROMPT {
        return Err(format!("assistant.send: `prompt` is longer than {MAX_PROMPT} characters"));
    }
    let shared = app.preferences.agent_shared_session;
    let tabs = tabs(app);
    let tab = resolve(&tabs, q.document.as_ref())?;
    own_chat(app, tab, "assistant.send")?;
    let planned = with_chat(app, tab, |chat, _| plan(chat)).ok_or_else(gone)??;
    let status = match planned {
        Plan::Start => "started",
        Plan::Pending => "queued",
        Plan::Hold => "waiting_for_agent",
        Plan::Connect => "connecting",
    };
    let connect = matches!(planned, Plan::Connect);
    let at = with_chat(app, tab, |chat, session| place(chat, session, &planned, prompt)).ok_or_else(gone)?;
    if connect {
        if tab.active {
            connect_active(app, ctx);
        } else {
            connect_background(app, tab.index, ctx);
        }
        with_chat(app, tab, |chat, _| retract_if_failed(chat, at)).ok_or_else(gone)??;
    }
    let mut out = with_chat(app, tab, |chat, session| info(chat, session, tab, shared)).ok_or_else(gone)?;
    put(&mut out, "status", json!(status));
    Ok(out)
}

/// `assistant.stop {document?}`: stop the turn the tab's Assistant is working on, as Stop does
/// (what waits for approval is declined; messages queued meanwhile stay queued). A prompt still
/// waiting for the agent to start is taken back.
pub(crate) fn stop(app: &mut SolveApp, q: AssistantStop) -> Result<Value, String> {
    require_shown(app)?;
    let shared = app.preferences.agent_shared_session;
    let tabs = tabs(app);
    let tab = resolve(&tabs, q.document.as_ref())?;
    own_chat(app, tab, "assistant.stop")?;
    let (stopping, dropped) = with_chat(app, tab, |chat, _| match chat.state() {
        State::Busy => (true, false),
        State::Starting if chat.queued.is_some() => {
            let at = chat.queued.take().and_then(|(_, _, at, _)| at);
            drop_message(chat, at);
            (false, true)
        }
        _ => (false, false),
    })
    .ok_or_else(gone)?;
    if stopping {
        if tab.active {
            cancel(app);
        } else {
            with_chat(app, tab, |chat, _| cancel_on(chat)).ok_or_else(gone)?;
        }
    }
    let mut out = with_chat(app, tab, |chat, session| info(chat, session, tab, shared)).ok_or_else(gone)?;
    put(&mut out, "stopped", json!(stopping));
    put(&mut out, "dropped_queued", json!(dropped));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::super::Revision;
    use super::super::backend::{ChatBackend, Event, PromptPart};
    use super::*;

    /// A backend that records what the Assistant asks of it.
    #[derive(Clone, Default)]
    struct Probe {
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl Probe {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().map(|c| c.clone()).unwrap_or_default()
        }
        fn note(&self, call: String) {
            if let Ok(mut calls) = self.calls.lock() {
                calls.push(call);
            }
        }
    }

    impl ChatBackend for Probe {
        fn poll(&mut self) -> Vec<Event> {
            Vec::new()
        }
        fn prompt(&mut self, parts: &[PromptPart]) {
            let text = parts.iter().find_map(|p| if let PromptPart::Text(t) = p { Some(t.clone()) } else { None }).unwrap_or_default();
            self.note(format!("prompt: {text}"));
        }
        fn cancel(&mut self) {
            self.note("cancel".into());
        }
        fn new_session(&mut self) {}
        fn answer_permission(&mut self, _key: u64, _option: Option<&str>) {}
        fn authenticate(&mut self, _method: &str) {}
        fn shutdown(&mut self, _wait: bool) {}
    }

    /// An app with the Assistant on, whose shown tab has a ready agent.
    fn fixture() -> (SolveApp, Probe, egui::Context) {
        let mut app = SolveApp::new(Session::default(), crate::Services::default());
        app.preferences.ai_features = true;
        app.preferences.agent_shared_session = false;
        app.preferences.names_from_file = false;
        let probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(probe.clone()));
        app.agent_chat.state = Some(State::Ready);
        (app, probe, crate::fonts::test_context())
    }

    /// A tab behind the shown one (index 1) with a ready agent of its own.
    fn tab_behind(app: &mut SolveApp, title: &str, path: Option<&str>) -> Probe {
        let mut session = Session::default();
        session.doc_mut().name = title.into();
        session.path = path.map(str::to_string);
        crate::documents::open_tab_behind(app, session).expect("a tab opens behind");
        let probe = Probe::default();
        let slot = app.docs.slot_mut(1).expect("the tab is behind the shown one");
        slot.agent_chat.backend = Some(Box::new(probe.clone()));
        slot.agent_chat.state = Some(State::Ready);
        probe
    }

    fn behind(app: &mut SolveApp) -> &mut AgentChat {
        &mut app.docs.slot_mut(1).expect("the tab is behind the shown one").agent_chat
    }

    fn doc(name: &str) -> Option<IdOrName> {
        Some(IdOrName::Name(name.into()))
    }

    fn send_to(app: &mut SolveApp, ctx: &egui::Context, document: Option<IdOrName>, prompt: &str) -> Result<Value, String> {
        send(app, ctx, AssistantSend { prompt: prompt.into(), document })
    }

    fn read_of(app: &mut SolveApp, document: Option<IdOrName>) -> Value {
        read(app, AssistantRead { document, since: None, limit: None }).expect("the tab reads")
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-bridge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the scratch folder is made");
        dir
    }

    /// Every tab shows with its Assistant's state: the shown one and one behind it.
    #[test]
    fn list_names_every_tab_with_the_state_of_its_assistant() {
        let (mut app, _probe, _ctx) = fixture();
        app.session.doc_mut().name = "Shown".into();
        let _behind = tab_behind(&mut app, "Behind", None);
        behind(&mut app).pending.push(Pending { text: "later".into(), image: false, context: Chips::default(), files: Vec::new() });
        let listed = list(&mut app).expect("the tabs list");
        let tabs = listed["tabs"].as_array().expect("a list of tabs");
        assert_eq!(tabs.len(), 2, "{listed}");
        let (shown, hidden) = (&tabs[0], &tabs[1]);
        assert_eq!((shown["title"].as_str(), shown["active"].as_bool()), (Some("Shown"), Some(true)), "{shown}");
        assert_eq!((hidden["title"].as_str(), hidden["active"].as_bool()), (Some("Behind"), Some(false)), "{hidden}");
        for tab in tabs {
            for key in
                ["document", "tab_id", "title", "path", "connected", "running", "queued", "waiting_approvals_count", "revision", "shared_session"]
            {
                assert!(tab.get(key).is_some(), "{key} in {tab}");
            }
            assert_eq!(tab["connected"], true, "{tab}");
            assert_eq!(tab["running"], false, "{tab}");
        }
        assert_ne!(shown["document"], hidden["document"]);
        assert_ne!(shown["tab_id"], hidden["tab_id"]);
        assert_eq!((shown["queued"].as_u64(), hidden["queued"].as_u64()), (Some(0), Some(1)));
        assert_eq!(listed["shared_session"], false);
    }

    /// A tab whose design lies outside the client's folders is not listed, and is refused by
    /// read, send and stop as a tab that is not open, without its path in any answer.
    #[test]
    fn tabs_outside_the_clients_folders_are_hidden_and_refused_without_naming_them() {
        let root = scratch("scope");
        let (inside, outside) = (root.join("inside"), root.join("outside"));
        std::fs::create_dir_all(&inside).expect("a folder");
        std::fs::create_dir_all(&outside).expect("a folder");
        let (open, secret) = (inside.join("open-part.sc"), outside.join("secret-part.sc"));
        std::fs::write(&open, b"{}").expect("a file");
        std::fs::write(&secret, b"{}").expect("a file");
        let (mut app, _probe, ctx) = fixture();
        let _open = tab_behind(&mut app, "Open", Some(&open.to_string_lossy()));
        let hidden = tab_behind(&mut app, "Hidden", Some(&secret.to_string_lossy()));
        let scope = || Some(vfs::PathScope::new([inside.clone()]));

        let listed = vfs::scoped(scope(), || list(&mut app)).expect("the tabs list");
        let titles: Vec<&str> = listed["tabs"].as_array().expect("tabs").iter().filter_map(|t| t["title"].as_str()).collect();
        assert_eq!(titles.len(), 2, "{listed}");
        assert!(!titles.contains(&"Hidden") && titles.contains(&"Open"), "{listed}");
        assert!(!listed.to_string().contains("secret-part"), "{listed}");

        let secret_text = secret.to_string_lossy().into_owned();
        for name in ["Hidden", secret_text.as_str()] {
            let by = || doc(name);
            let refused = [
                vfs::scoped(scope(), || read(&mut app, AssistantRead { document: by(), since: None, limit: None })),
                vfs::scoped(scope(), || send(&mut app, &ctx, AssistantSend { prompt: "hello".into(), document: by() })),
                vfs::scoped(scope(), || stop(&mut app, AssistantStop { document: by() })),
            ];
            for result in refused {
                let error = result.expect_err("a tab outside the folders is refused");
                assert!(error.contains("no Assistant tab matches"), "{error}");
                if name == "Hidden" {
                    assert!(!error.contains("secret-part"), "{error}");
                }
            }
        }
        // Nor by the id it has in the other list of tabs.
        let hidden_id = vfs::scoped(None, || list(&mut app)).expect("unconfined list")["tabs"][1]["document_id"].clone();
        let id = hidden_id.as_str().expect("an id").to_string();
        let error = vfs::scoped(scope(), || read(&mut app, AssistantRead { document: doc(&id), since: None, limit: None })).expect_err("refused");
        assert!(!error.contains("secret-part") && !error.contains(&*outside.to_string_lossy()), "{error}");
        assert!(hidden.calls().is_empty(), "nothing was sent to the hidden tab: {:?}", hidden.calls());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With no `document`, the shown tab; when it is not one the client may use there is no default.
    #[test]
    fn a_shown_tab_outside_the_clients_folders_is_no_default() {
        let root = scratch("shown");
        let (inside, outside) = (root.join("inside"), root.join("outside"));
        std::fs::create_dir_all(&inside).expect("a folder");
        std::fs::create_dir_all(&outside).expect("a folder");
        let secret = outside.join("shown-secret.sc");
        std::fs::write(&secret, b"{}").expect("a file");
        let (mut app, _probe, ctx) = fixture();
        app.session.path = Some(secret.to_string_lossy().into_owned());
        let scope = Some(vfs::PathScope::new([inside]));
        vfs::scoped(scope, || {
            assert_eq!(list(&mut app).expect("lists")["tabs"].as_array().map(Vec::len), Some(0));
            let error = read(&mut app, AssistantRead { document: None, since: None, limit: None }).expect_err("no default");
            assert!(error.contains("no default Assistant tab") && !error.contains("shown-secret"), "{error}");
            assert!(send_to(&mut app, &ctx, None, "hello").is_err());
            assert!(stop(&mut app, AssistantStop { document: None }).is_err());
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    /// All four refuse cleanly with the Assistant off, and none changes anything.
    #[test]
    fn every_method_refuses_while_the_assistant_is_off() {
        let (mut app, probe, ctx) = fixture();
        app.preferences.ai_features = false;
        let off = |r: Result<Value, String>| r.expect_err("refused while the Assistant is off");
        for error in [
            off(list(&mut app)),
            off(read(&mut app, AssistantRead { document: None, since: None, limit: None })),
            off(send_to(&mut app, &ctx, None, "hello")),
            off(stop(&mut app, AssistantStop { document: None })),
        ] {
            assert!(error.contains("Assistant is turned off"), "{error}");
        }
        assert!(app.agent_chat.items.is_empty() && probe.calls().is_empty());
    }

    /// A prompt on the shown tab starts its turn and puts it in the conversation, while the
    /// message box, its picks and the files on the next message stay the person's.
    #[test]
    fn send_starts_a_turn_on_the_shown_tab_and_leaves_the_composer_alone() {
        let (mut app, probe, ctx) = fixture();
        app.agent_chat.input = "half a thought".into();
        app.agent_chat.pills.push(super::super::Pill { id: 1, label: "Face".into(), context: Chips::default() });
        app.agent_chat.add_file(super::super::attach::Attachment::imported("part.step".into()));
        app.agent_chat.attach_view = true;
        let reply = send_to(&mut app, &ctx, None, "  Fillet the top edges by 2 mm  ").expect("sent");
        assert_eq!(reply["status"], "started", "{reply}");
        assert_eq!(reply["running"], true, "{reply}");
        assert_eq!(probe.calls(), ["prompt: Fillet the top edges by 2 mm"]);
        assert!(matches!(app.agent_chat.items.last(), Some(Item::User { text, .. }) if text == "Fillet the top edges by 2 mm"));
        assert_eq!(app.agent_chat.state(), State::Busy);
        assert_eq!(app.agent_chat.input, "half a thought");
        assert_eq!(app.agent_chat.pills.len(), 1);
        assert_eq!(app.agent_chat.attachments.len(), 1);
        assert!(app.agent_chat.attach_view);
        assert!(app.agent_chat.pending.is_empty());
    }

    /// While a turn runs, a prompt queues behind it (and goes with what the person queued); while
    /// the agent starts it waits for it; one message already waiting for the start is not replaced.
    #[test]
    fn send_queues_behind_a_running_turn_and_a_starting_agent() {
        let (mut app, probe, ctx) = fixture();
        send_to(&mut app, &ctx, None, "first").expect("started");
        let queued = send_to(&mut app, &ctx, None, "second").expect("queued");
        assert_eq!((queued["status"].as_str(), queued["queued"].as_u64()), (Some("queued"), Some(1)), "{queued}");
        assert_eq!(probe.calls(), ["prompt: first"], "the second waits for the turn to end");
        assert!(matches!(app.agent_chat.pending.as_slice(), [Pending { text, .. }] if text == "second"));

        let (mut app, probe, ctx) = app_starting();
        let held = send_to(&mut app, &ctx, None, "when ready").expect("held");
        assert_eq!(held["status"], "waiting_for_agent", "{held}");
        assert!(probe.calls().is_empty());
        assert!(matches!(&app.agent_chat.queued, Some((text, ..)) if text == "when ready"));
        let error = send_to(&mut app, &ctx, None, "another").expect_err("one message waits already");
        assert!(error.contains("already waits"), "{error}");
        // Stop takes the waiting prompt back: nothing runs when the agent is ready.
        let stopped = stop(&mut app, AssistantStop { document: None }).expect("stopped");
        assert_eq!((stopped["stopped"].as_bool(), stopped["dropped_queued"].as_bool()), (Some(false), Some(true)), "{stopped}");
        assert!(app.agent_chat.queued.is_none() && app.agent_chat.items.is_empty());
    }

    fn app_starting() -> (SolveApp, Probe, egui::Context) {
        let (mut app, probe, ctx) = fixture();
        app.agent_chat.state = Some(State::Starting);
        (app, probe, ctx)
    }

    /// The person's own waiting messages (after Stop) and a pending sign-in are not sent over.
    #[test]
    fn send_does_not_mix_with_the_persons_waiting_messages_or_a_sign_in() {
        let (mut app, probe, ctx) = fixture();
        app.agent_chat.pending.push(Pending { text: "mine".into(), image: false, context: Chips::default(), files: Vec::new() });
        let error = send_to(&mut app, &ctx, None, "harness").expect_err("refused");
        assert!(error.contains("left messages waiting"), "{error}");
        assert_eq!(app.agent_chat.pending.len(), 1);
        app.agent_chat.pending.clear();
        app.agent_chat.state = Some(State::NeedsAuth);
        assert!(send_to(&mut app, &ctx, None, "harness").expect_err("refused").contains("sign in"));
        assert!(probe.calls().is_empty() && app.agent_chat.items.is_empty());
    }

    /// A tab behind the shown one has an Assistant of its own: the prompt starts its turn there,
    /// and the shown tab's conversation, composer and design are not touched.
    #[test]
    fn send_to_a_background_tab_starts_its_own_turn() {
        let (mut app, shown, ctx) = fixture();
        app.agent_chat.input = "typing here".into();
        let hidden = tab_behind(&mut app, "Behind", None);
        let reply = send_to(&mut app, &ctx, doc("Behind"), "Add a 5 mm hole").expect("sent");
        assert_eq!(
            (reply["status"].as_str(), reply["active"].as_bool(), reply["running"].as_bool()),
            (Some("started"), Some(false), Some(true)),
            "{reply}"
        );
        assert_eq!(hidden.calls(), ["prompt: Add a 5 mm hole"]);
        assert!(shown.calls().is_empty() && app.agent_chat.items.is_empty());
        assert_eq!(app.agent_chat.input, "typing here");
        assert!(matches!(behind(&mut app).items.last(), Some(Item::User { text, .. }) if text == "Add a 5 mm hole"));
        let queued = send_to(&mut app, &ctx, doc("Behind"), "and a second one").expect("queued behind the turn");
        assert_eq!(queued["status"], "queued", "{queued}");
        // By id too, and the id the list gave.
        let listed = list(&mut app).expect("lists");
        let id = listed["tabs"][1]["document"].as_str().expect("an id").to_string();
        assert_eq!(read_of(&mut app, doc(&id))["title"], "Behind");
    }

    /// A tab behind the shown one whose Assistant is not running is started, as Connect starts it;
    /// when it cannot start, the prompt is taken back and the reason is the error.
    #[test]
    fn send_to_a_background_tab_connects_it_or_says_why_not() {
        let (mut app, _shown, ctx) = fixture();
        let _hidden = tab_behind(&mut app, "Behind", None);
        {
            let chat = behind(&mut app);
            chat.backend = None;
            chat.state = None;
        }
        // No agent is installed or configured in a test: the start fails, with the chat's own words.
        let error = send_to(&mut app, &ctx, doc("Behind"), "Make it taller").expect_err("cannot start");
        assert!(error.contains("could not start") && error.contains("nothing was sent"), "{error}");
        let chat = behind(&mut app);
        assert_eq!(chat.state(), State::Failed, "a start was tried on the tab behind");
        assert!(chat.queued.is_none(), "the prompt was taken back");
        assert!(!chat.items.iter().any(|i| matches!(i, Item::User { .. })), "no message is left in the conversation");
        assert!(chat.items.iter().any(|i| matches!(i, Item::Notice { error: true, .. })), "the reason stays in the conversation");
    }

    /// With the shared conversation only the shown tab has an Assistant: the others are refused.
    #[test]
    fn a_shared_conversation_is_only_the_shown_tabs() {
        let (mut app, probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        let hidden = tab_behind(&mut app, "Behind", None);
        let listed = list(&mut app).expect("lists");
        assert_eq!(listed["shared_session"], true);
        assert_eq!(listed["tabs"][1]["connected"], false, "{listed}");
        for error in [
            send_to(&mut app, &ctx, doc("Behind"), "hello").expect_err("refused"),
            read(&mut app, AssistantRead { document: doc("Behind"), since: None, limit: None }).expect_err("refused"),
            stop(&mut app, AssistantStop { document: doc("Behind") }).expect_err("refused"),
        ] {
            assert!(error.contains("Keep one chat across design tabs"), "{error}");
        }
        assert!(hidden.calls().is_empty() && behind(&mut app).items.is_empty());
        // The shown tab's is still reachable.
        assert_eq!(send_to(&mut app, &ctx, None, "hello").expect("sent")["status"], "started");
        assert_eq!(probe.calls(), ["prompt: hello"]);
    }

    /// Stop asks the agent to stop the running turn, on the shown tab and on one behind it, and
    /// does nothing to one that is idle.
    #[test]
    fn stop_cancels_the_running_turn_on_the_named_tab() {
        let (mut app, shown, ctx) = fixture();
        let hidden = tab_behind(&mut app, "Behind", None);
        let idle = stop(&mut app, AssistantStop { document: None }).expect("idle");
        assert_eq!((idle["stopped"].as_bool(), idle["dropped_queued"].as_bool()), (Some(false), Some(false)), "{idle}");
        assert!(shown.calls().is_empty());

        send_to(&mut app, &ctx, doc("Behind"), "work").expect("sent");
        let stopped = stop(&mut app, AssistantStop { document: doc("Behind") }).expect("stopped");
        assert_eq!(stopped["stopped"], true, "{stopped}");
        assert_eq!(hidden.calls(), ["prompt: work", "cancel"]);
        assert!(shown.calls().is_empty());
        assert!(behind(&mut app).stopped);

        send_to(&mut app, &ctx, None, "shown work").expect("sent");
        assert_eq!(stop(&mut app, AssistantStop { document: None }).expect("stopped")["stopped"], true);
        assert_eq!(shown.calls(), ["prompt: shown work", "cancel"]);
        assert!(app.agent_chat.stopped);
    }

    /// What a harness reads back: a page of the transcript, the changes of the turns, what waits
    /// for approval, the failed calls and the design's feature errors.
    #[test]
    fn read_pages_the_transcript_and_reports_changes_failures_approvals_and_feature_errors() {
        let (mut app, _probe, _ctx) = fixture();
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).expect("a box");
        let broken = app.session.model.results.first_mut().expect("a feature was built");
        broken.error = Some("Fillet failed: the radius is too large".into());
        let broken_id = broken.id;
        let chat = &mut app.agent_chat;
        chat.push(Item::User { text: "Fillet it".into(), image: false, pictures: Vec::new(), context: Chips::default(), files: Vec::new() });
        chat.push(Item::Tool {
            id: "t1".into(),
            title: "solid.fillet".into(),
            kind: "execute".into(),
            status: Some(ToolStatus::Failed),
            input: Some(json!({"command": "solid.fillet", "params": {"radius": 99}})),
            output: Some("the radius is too large for the edges".into()),
        });
        chat.push(Item::Tool {
            id: "t2".into(),
            title: "solid.box".into(),
            kind: "execute".into(),
            status: Some(ToolStatus::Completed),
            input: Some(json!({"command": "solid.box", "params": {}})),
            output: Some("ok".into()),
        });
        chat.push(Item::Notice { text: "The agent stopped answering".into(), error: true });
        chat.push(Item::Notice { text: "just so you know".into(), error: false });
        chat.push(Item::Changes {
            steps: 2,
            summary: vec!["+ Box1".into(), "~ Fillet2".into()],
            features: vec![1, 2],
            revision: Revision::of(&Arc::new(1u8)),
            history: Revision::of(&Arc::new(2u8)),
            undone: false,
        });
        chat.push(Item::Approval { id: 7, title: "file.save".into(), tool: "file.save".into(), answer: None });
        chat.push(Item::Approval { id: 6, title: "doc.open".into(), tool: "doc.open".into(), answer: Some(false) });

        let read = read_of(&mut app, None);
        assert_eq!((read["total"].as_u64(), read["next"].as_u64(), read["has_more"].as_bool()), (Some(8), Some(8), Some(false)), "{read}");
        assert_eq!(read["items"].as_array().map(Vec::len), Some(8));
        assert_eq!(read["items"][1]["status"], "failed");
        let failures = read["failures"].as_array().expect("failures");
        assert_eq!(failures.len(), 2, "{read}");
        assert_eq!(failures[0]["command"], "solid.fillet");
        assert_eq!(failures[0]["params"], json!({"radius": 99}));
        assert_eq!(failures[0]["error"], "the radius is too large for the edges");
        assert_eq!(failures[1]["source"], "notice");
        assert_eq!(failures[1]["command"], Value::Null);
        for f in failures {
            assert_eq!(f["document_id"], read["document_id"], "{f}");
            assert_eq!(f["revision"], read["revision"], "{f}");
        }
        assert_eq!(read["changes"][0]["summary"], json!(["+ Box1", "~ Fillet2"]));
        assert_eq!((read["changes"][0]["steps"].as_u64(), read["changes"][0]["features"].clone()), (Some(2), json!([1, 2])));
        assert_eq!(read["waiting_approvals"].as_array().map(Vec::len), Some(1), "{read}");
        assert_eq!(read["waiting_approvals"][0]["title"], "file.save");
        let errors = read["feature_errors"].as_array().expect("feature errors");
        assert_eq!(errors.len(), 1, "{read}");
        assert_eq!((errors[0]["feature"].as_u64(), errors[0]["error"].as_str()), (Some(broken_id), Some("Fillet failed: the radius is too large")));

        // Pages: the newest `limit` without `since`, then on from where one ended.
        let tail = read_with(&mut app, None, Some(3));
        assert_eq!((tail["since"].as_u64(), tail["next"].as_u64(), tail["has_more"].as_bool()), (Some(5), Some(8), Some(false)), "{tail}");
        assert_eq!(tail["items"][0]["index"], 5);
        let first = read_with(&mut app, Some(0), Some(3));
        assert_eq!((first["since"].as_u64(), first["next"].as_u64(), first["has_more"].as_bool()), (Some(0), Some(3), Some(true)), "{first}");
        let next = first["next"].as_u64().and_then(|n| usize::try_from(n).ok());
        let second = read_with(&mut app, next, Some(3));
        assert_eq!(second["items"][0]["index"], 3, "{second}");
        // `since` also narrows the failures to the newer ones.
        let late = read_with(&mut app, Some(3), None);
        assert_eq!(late["failures"].as_array().map(Vec::len), Some(1), "{late}");
        assert_eq!(late["items"].as_array().map(Vec::len), Some(5));
        // Reading changes nothing in the conversation or the composer.
        assert_eq!(app.agent_chat.items.len(), 8);
    }

    fn read_with(app: &mut SolveApp, since: Option<usize>, limit: Option<usize>) -> Value {
        read(app, AssistantRead { document: None, since, limit }).expect("reads")
    }

    /// Long messages and tool output are cut to what fits an answer.
    #[test]
    fn long_texts_are_cut() {
        let (mut app, _probe, _ctx) = fixture();
        let long = "x".repeat(MAX_TEXT * 2);
        app.agent_chat.push(Item::Agent { thought: false, text: long });
        app.agent_chat.push(Item::Tool {
            id: "t".into(),
            title: "solid.box".into(),
            kind: "execute".into(),
            status: Some(ToolStatus::Failed),
            input: Some(json!({"command": "solid.box", "params": {"blob": "y".repeat(MAX_DETAIL * 2)}})),
            output: Some("z".repeat(MAX_DETAIL * 2)),
        });
        let read = read_of(&mut app, None);
        assert!(read["items"][0]["text"].as_str().is_some_and(|t| t.chars().count() <= MAX_TEXT + 1), "agent text cut");
        assert!(read["failures"][0]["error"].as_str().is_some_and(|t| t.chars().count() <= MAX_DETAIL + 1), "error cut");
        assert!(read["failures"][0]["params"].is_string(), "a long params object is sent as cut text: {}", read["failures"][0]["params"]);
    }

    /// Prompts and documents that cannot be used are refused before anything happens.
    #[test]
    fn bad_prompts_and_documents_are_refused() {
        let (mut app, probe, ctx) = fixture();
        for prompt in ["", "   \n\t "] {
            let error = send_to(&mut app, &ctx, None, prompt).expect_err("empty");
            assert!(error.contains("non-empty"), "{error}");
        }
        let error = send_to(&mut app, &ctx, None, &"a".repeat(MAX_PROMPT + 1)).expect_err("too long");
        assert!(error.contains("longer than"), "{error}");
        let error = send_to(&mut app, &ctx, doc("Nothing"), "hello").expect_err("no such tab");
        assert!(error.contains("no Assistant tab matches `Nothing`"), "{error}");
        // Two tabs of one title are not guessed between.
        let _a = tab_behind(&mut app, "Twin", None);
        app.session.doc_mut().name = "Twin".into();
        let error = send_to(&mut app, &ctx, doc("Twin"), "hello").expect_err("ambiguous");
        assert!(error.contains("names 2 tabs"), "{error}");
        assert!(probe.calls().is_empty() && app.agent_chat.items.is_empty());
    }

    /// The bridge is the app's own: no engine command (so no plugin reaches it, as a plugin only
    /// runs commands of the catalog), no method that answers the person's questions.
    #[test]
    fn the_bridge_is_no_engine_command_and_has_no_approval_method() {
        for id in ["assistant.list", "assistant.read", "assistant.send", "assistant.stop", "assistant.approve", "assistant.permission"] {
            assert!(solidcraft_engine::find_command(id).is_none(), "{id} is an engine command");
        }
        assert!(solidcraft_engine::command_specs().iter().all(|c| !c.id.starts_with("assistant.")));
    }
}
