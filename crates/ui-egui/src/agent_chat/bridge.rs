//! The Assistant bridge for an external harness (#23624, stage 3; #24085): `assistant.list`,
//! `assistant.read`, `assistant.send`, `assistant.stop`, `assistant.reset` and `assistant.wait` on
//! the control channel, which the MCP tools `assistant_list`, `assistant_read`, `assistant_send`,
//! `assistant_stop`, `assistant_reset` and `assistant_wait` call.
//!
//! A harness (Claude Code, a script) hands small local CAD work to the built-in Assistant of a
//! design tab and reads back what it did: the diff summaries of its turns, its failed tool calls
//! and the design's feature errors. It only ever acts as the person typing could:
//!
//! - The six methods are the desktop app's own: none is an engine command (so no plugin reaches
//!   them) and none is in the chat's gate (`gate::METHODS`), so the Assistant itself can never
//!   list, read, wait on, reset, prompt or stop an Assistant, its own or another tab's.
//! - Approvals stay in the window. There is no method to answer a question the Assistant asks, and
//!   a prompt sent here runs under the same mode and policy as one that was typed.
//! - A tab whose design file lies outside the folders the client may use (`vfs::check`) is not
//!   listed and is refused like a tab that does not exist, without naming it.
//! - A prompt goes into the conversation as a message of its own: the message box, its picks and
//!   the files on the next message are the person's, and stay as they are.
//! - Nothing here is published to the watchers of the design (`DocumentWatch`): the answers go to
//!   the one client that asked.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::io::vfs;

use super::agents;
use super::backend::ToolStatus;
use super::context::Context as Chips;
use super::{
    AgentChat, Item, MAX_PENDING, MAX_PROMPT, Pending, State, bridge_allow_paths, cancel, cancel_on, decline_all, decline_all_on, end_turn,
    end_turn_on, shown, start_turn_with_on, typed_request,
};
use crate::SolveApp;
use crate::control::{ControlRequest, ControlResponse};
use crate::control_params::{AssistantRead, AssistantReset, AssistantSend, AssistantStop, AssistantWait, ConversationParam, IdOrName};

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
/// Default wait duration for `assistant.wait`, in milliseconds.
const DEFAULT_WAIT_TIMEOUT_MS: u64 = 30_000;
/// Maximum wait duration for `assistant.wait`, in milliseconds.
const MAX_WAIT_TIMEOUT_MS: u64 = 120_000;
/// Maximum tabs one `assistant.wait` may watch at once.
const MAX_WAIT_DOCUMENTS: usize = 64;
/// Maximum concurrent `assistant.wait` requests held by the window.
const MAX_PENDING_WAITS: usize = 64;
/// Maximum repaint interval while at least one `assistant.wait` is pending.
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(250);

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
    dedicated_chat: bool,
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
    let active_dedicated = app.docs.active_dedicated_chat;
    (0..app.docs.count())
        .filter_map(|index| {
            let (session, tab_id, dedicated_chat) = if index == active {
                (&app.session, active_tab, active_dedicated)
            } else {
                let slot = app.docs.slot(index)?;
                (&slot.session, slot.tab, slot.dedicated_chat)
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
                dedicated_chat,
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
        let hits: Vec<&Tab> = tabs.iter().filter(|t| rule(t)).collect();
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

/// The tab id that currently holds the shared Assistant (`agent_shared_session`): while a shared
/// turn is running or active on a still-open `target_tab`, that tab owns the shared chat even if
/// another tab is shown; otherwise the shown tab holds it.
fn shared_owner_tab(app: &SolveApp, tabs: &[Tab]) -> Option<u64> {
    if !app.preferences.agent_shared_session {
        return None;
    }
    let main_chat =
        if app.docs.active_dedicated_chat && app.docs.viewing_dedicated { app.docs.shared_agent_chat.as_deref() } else { Some(&app.agent_chat) };
    if let Some(chat) = main_chat
        && let Some(target) = chat.target_tab()
        && (chat.state() == State::Busy || chat.has_active_turn())
        && app.docs.tab_index(target).is_some()
    {
        return Some(target);
    }
    tabs.iter().find(|t| t.active).map(|t| t.tab_id).or_else(|| Some(app.docs.current_tab()))
}

fn tab_owns_chat(tab: &Tab, shared_owner: Option<u64>) -> bool {
    tab.dedicated_chat || shared_owner.is_none_or(|owner| tab.tab_id == owner)
}

/// Enforce Main ownership in shared-session mode (`shared_owner_tab`): another tab's Main
/// conversation cannot be read or driven while another tab holds the shared session.
fn own_shared_main(tabs: &[Tab], tab: &Tab, shared_owner: Option<u64>, method: &str) -> Result<(), String> {
    if let Some(owner) = shared_owner
        && tab.tab_id != owner
    {
        let owner_is_shown = tabs.iter().any(|t| t.tab_id == owner && t.active);
        if !owner_is_shown {
            return Err(format!(
                "{method}: Keep one chat across design tabs is on, and the running Assistant turn belongs to another tab (see `assistant.list`); name that tab with `document` or wait for it to finish"
            ));
        }
        return Err(format!(
            "{method}: Keep one chat across design tabs is on, so the Assistant belongs to the shown tab only: show that tab first, or leave `document` out"
        ));
    }
    Ok(())
}

/// With the shared conversation (Preferences → Keep one chat across design tabs) only the tab
/// holding the shared Assistant (`shared_owner_tab`) or a tab with its own dedicated Assistant may
/// be read or driven: another tab's own conversation is empty and not theirs to read or start.
fn own_chat(tabs: &[Tab], tab: &Tab, shared_owner: Option<u64>, method: &str) -> Result<(), String> {
    if !tab.dedicated_chat {
        own_shared_main(tabs, tab, shared_owner, method)?;
    }
    Ok(())
}

/// Choose the exact conversation on `tab`, applying `conversation` when given and preserving
/// omitted-field routing when left out (#26674).
fn resolve_conversation(
    shared: bool,
    tabs: &[Tab],
    tab: &Tab,
    shared_owner: Option<u64>,
    conversation: Option<ConversationParam>,
    method: &str,
) -> Result<WaitConversation, String> {
    match conversation {
        None => {
            own_chat(tabs, tab, shared_owner, method)?;
            Ok(WaitConversation::for_tab(shared, tab))
        }
        Some(ConversationParam::Dedicated) => {
            if !shared || !tab.dedicated_chat {
                return Err(format!("{method}: tab `{}` has no dedicated assistant", clip(&tab.title, 80)));
            }
            Ok(WaitConversation::Dedicated)
        }
        Some(ConversationParam::Main) => {
            if !shared {
                if tab.dedicated_chat {
                    return Err(format!(
                        "{method}: tab `{}` has no main conversation while Keep one chat across design tabs is off",
                        clip(&tab.title, 80)
                    ));
                }
                return Ok(WaitConversation::PerTab);
            }
            own_shared_main(tabs, tab, shared_owner, method)?;
            Ok(WaitConversation::SharedMain)
        }
    }
}

/// Run `f` on the conversation and the design of `tab`, the shown one or a tab behind it (reading
/// the Main assistant for the background owner of a shared session when `use_shared_chat` is set).
fn with_chat<T>(app: &mut SolveApp, tab: &Tab, use_shared_chat: bool, f: impl FnOnce(&mut AgentChat, &mut Session) -> T) -> Option<T> {
    if tab.active {
        let chat = if app.docs.active_dedicated_chat && !app.docs.viewing_dedicated {
            app.docs.active_tab_dedicated_chat.as_deref_mut().unwrap_or(&mut app.agent_chat)
        } else {
            &mut app.agent_chat
        };
        Some(f(chat, &mut app.session))
    } else if use_shared_chat && !tab.dedicated_chat {
        if app.docs.active_dedicated_chat && app.docs.viewing_dedicated {
            let (slot, shared_chat) = app.docs.slot_and_shared_mut(tab.index);
            slot.map(|slot| f(shared_chat.unwrap_or(&mut slot.agent_chat), &mut slot.session))
        } else {
            let SolveApp { agent_chat, docs, .. } = app;
            docs.slot_mut(tab.index).map(|slot| f(agent_chat, &mut slot.session))
        }
    } else {
        app.docs.slot_mut(tab.index).map(|slot| f(&mut slot.agent_chat, &mut slot.session))
    }
}

/// Dispatch `f` to `target`: explicit `conversation` choices use [`with_wait_conversation`] (strictly
/// bound to the mode/chat they named), while omitted requests preserve [`with_chat`] routing even
/// if `agent_shared_session` changed before an open dedicated tab finished transitioning.
fn with_resolved_conversation<T>(
    app: &mut SolveApp,
    tab: &Tab,
    explicit: Option<ConversationParam>,
    target: WaitConversation,
    shared: bool,
    f: impl FnOnce(&mut AgentChat, &mut Session) -> T,
) -> Option<T> {
    if explicit.is_some() { with_wait_conversation(app, tab, target, f) } else { with_chat(app, tab, shared && !tab.dedicated_chat, f) }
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
fn info(chat: &AgentChat, session: &mut Session, tab: &Tab, shared: bool, own: bool) -> Value {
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
        "dedicated_chat": tab.dedicated_chat,
    })
}

/// `assistant.list`: the tabs this client may use, each with the state of its Assistant.
pub(crate) fn list(app: &mut SolveApp) -> Result<Value, String> {
    require_shown(app)?;
    let shared = app.preferences.agent_shared_session;
    let tabs = tabs(app);
    let shared_owner = shared_owner_tab(app, &tabs);
    let listed: Vec<Value> = tabs
        .iter()
        .filter_map(|tab| {
            let own = tab_owns_chat(tab, shared_owner);
            let use_shared = shared && own && !tab.dedicated_chat;
            with_chat(app, tab, use_shared, |chat, session| info(chat, session, tab, shared, own))
        })
        .collect();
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
fn item_json(index: u64, item: &Item) -> Value {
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
        Item::Notice { text, error, .. } => json!({"index": index, "kind": "notice", "text": clip(text, MAX_TEXT), "error": error}),
    }
}

/// A question that still waits for the person: the Assistant's own (`permission`) or a request of
/// its tools that SolidCraft holds (`approval`). Listed to be seen, never to be answered.
fn waiting_json(index: u64, item: &Item) -> Option<Value> {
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
fn failure_json(index: u64, item: &Item, document_id: &str, revision: u64) -> Option<Value> {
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
        Item::Notice { text, error: true, .. } => Some(json!({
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

/// Compact snapshot of a tab's document/model state for orchestrators (`assistant.read` /
/// `assistant.wait` with `include_model_summary: true`, or automatically when a waited turn
/// settles).
fn model_summary(session: &mut Session) -> Value {
    let document_revision = session.design_revision();
    let bodies_count = session.model.state().bodies.len();
    let features_count = session.doc.features.len();
    let failed_features: Vec<Value> = session
        .model
        .results
        .iter()
        .filter_map(|r| {
            let error = r.error.as_deref()?;
            Some(json!({
                "id": r.id,
                "name": r.name,
                "error": clip(error, MAX_DETAIL),
            }))
        })
        .take(MAX_LISTED)
        .collect();
    json!({
        "document_revision": document_revision,
        "bodies_count": bodies_count,
        "features_count": features_count,
        "failed_features": failed_features,
    })
}

/// Monotonic count of all transcript items seen in `chat`, including evicted ones.
fn chat_total(chat: &AgentChat) -> u64 {
    chat.evicted_items.saturating_add(chat.items.len() as u64)
}

/// Build the `assistant.read` snapshot for `tab`.
fn read_snapshot(
    chat: &AgentChat,
    session: &mut Session,
    tab: &Tab,
    shared: bool,
    own: bool,
    since: Option<u64>,
    limit: usize,
    summary_only: bool,
    include_model_summary: bool,
) -> Value {
    let mut out = info(chat, session, tab, shared, own);
    let first = chat.evicted_items;
    let total = chat_total(chat);
    let truncated = since.is_some_and(|s| s < first);
    let start_seq = since.map_or_else(|| total.saturating_sub(limit as u64).max(first), |s| s.clamp(first, total));
    let end_seq = start_seq.saturating_add(limit as u64).min(total);
    let from_seq = since.map_or(first, |s| s.clamp(first, total));
    let start = usize::try_from(start_seq - first).unwrap_or(chat.items.len());
    let end = usize::try_from(end_seq - first).unwrap_or(chat.items.len());
    let from = usize::try_from(from_seq - first).unwrap_or(chat.items.len());
    let seq = |offset: usize| first.saturating_add(offset as u64);
    let document_id = session.document_id.clone();
    let revision = session.design_revision();
    let items: Vec<Value> = if summary_only {
        let slice = &chat.items[start..end];
        let last_agent = slice.iter().rposition(|i| matches!(i, Item::Agent { thought: false, .. }));
        slice
            .iter()
            .enumerate()
            .filter(|(rel, item)| {
                Some(*rel) == last_agent
                    || matches!(item, Item::Notice { error: true, .. } | Item::Approval { answer: None, .. } | Item::Permission { answer: None, .. })
            })
            .map(|(rel, item)| item_json(seq(start + rel), item))
            .collect()
    } else {
        chat.items.iter().enumerate().skip(start).take(end - start).map(|(n, i)| item_json(seq(n), i)).collect()
    };
    let changes: Vec<Value> =
        chat.items.iter().enumerate().skip(from).filter(|(_, i)| matches!(i, Item::Changes { .. })).map(|(n, i)| item_json(seq(n), i)).collect();
    let waiting: Vec<Value> = chat.items.iter().enumerate().filter_map(|(n, i)| waiting_json(seq(n), i)).collect();
    let failures: Vec<Value> =
        chat.items.iter().enumerate().skip(from).filter_map(|(n, i)| failure_json(seq(n), i, &document_id, revision)).collect();
    put(&mut out, "total", json!(total));
    put(&mut out, "since", json!(start_seq));
    put(&mut out, "next", json!(end_seq));
    put(&mut out, "has_more", json!(end_seq < total));
    put(&mut out, "truncated", json!(truncated));
    if summary_only {
        put(&mut out, "summary_only", json!(true));
    }
    put(&mut out, "items", json!(items));
    put(&mut out, "changes", json!(newest(changes)));
    put(&mut out, "waiting_approvals", json!(waiting));
    put(&mut out, "failures", json!(newest(failures)));
    put(&mut out, "feature_errors", json!(feature_errors(session)));
    if include_model_summary {
        put(&mut out, "model", model_summary(session));
    }
    out
}

/// `assistant.read {document?, conversation?, since?, limit?, summary_only?, include_model_summary?}`:
/// the selected conversation's state, a page of its transcript (`items`, each with its `index`;
/// `next` is the `since` of the following page), the summaries of its turns' changes, what waits for
/// approval, its failed calls and error notices, and the design's current feature errors. `since`
/// also limits `changes` and `failures`.
pub(crate) fn read(app: &mut SolveApp, q: AssistantRead) -> Result<Value, String> {
    require_shown(app)?;
    let shared = app.preferences.agent_shared_session;
    let tabs = tabs(app);
    let shared_owner = shared_owner_tab(app, &tabs);
    let tab = resolve(&tabs, q.document.as_ref())?;
    let target = resolve_conversation(shared, &tabs, tab, shared_owner, q.conversation, "assistant.read")?;
    let limit = q.limit.unwrap_or(DEFAULT_READ_LIMIT).clamp(1, MAX_READ_LIMIT);
    let since = q.since;
    let summary_only = q.summary_only;
    let include_model_summary = q.include_model_summary;
    with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, session| {
        read_snapshot(chat, session, tab, shared, true, since, limit, summary_only, include_model_summary)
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
fn place(chat: &mut AgentChat, session: &Session, target_tab: Option<u64>, plan: &Plan, text: String) -> Option<usize> {
    if matches!(plan, Plan::Pending) {
        chat.pending.push(Pending { text, image: false, context: Chips::default(), files: Vec::new(), quotes: Vec::new(), request: None });
        return None;
    }
    chat.push(Item::User {
        text: text.clone(),
        image: false,
        pictures: Vec::new(),
        context: Chips::default(),
        files: Vec::new(),
        quotes: Vec::new(),
    });
    chat.chips_version += 1;
    let at = chat.items.len().checked_sub(1);
    if matches!(plan, Plan::Start) {
        start_turn_with_on(chat, session, target_tab, text, false, at, Vec::new(), None, None, None);
    } else {
        let request = typed_request(&text);
        chat.queued = Some((text, false, at, Vec::new(), request));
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
            Item::Notice { text, error: true, .. } => Some(clip(text, 300)),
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

#[cfg(not(target_arch = "wasm32"))]
fn connect_active_dedicated(app: &mut SolveApp, ctx: &egui::Context) {
    let entries = agents::entries(app);
    let SolveApp { docs, preferences, services, agent_chat, session, .. } = app;
    let Some(chat) = docs.active_tab_dedicated_chat.as_deref_mut() else { return };
    chat.disconnect_document(session, false);
    let entry = agents::pick_entry(&entries, chat.agent_id.as_deref(), &preferences.agent_default);
    let mut starter = agent_chat.control_starter.take();
    super::connect_on(chat, preferences, services, entry, starter.as_mut(), ctx);
    agent_chat.control_starter = starter;
}

#[cfg(target_arch = "wasm32")]
fn connect_active_dedicated(_app: &mut SolveApp, _ctx: &egui::Context) {}

#[cfg(not(target_arch = "wasm32"))]
fn connect_shared_main(app: &mut SolveApp, tab: &Tab, ctx: &egui::Context) {
    if app.docs.active_dedicated_chat && app.docs.viewing_dedicated {
        let entries = agents::entries(app);
        let SolveApp { docs, preferences, services, agent_chat, session, .. } = app;
        let mut starter = agent_chat.control_starter.take();
        if tab.active {
            if let Some(chat) = docs.shared_agent_chat.as_deref_mut() {
                chat.disconnect_document(session, false);
                let entry = agents::pick_entry(&entries, chat.agent_id.as_deref(), &preferences.agent_default);
                super::connect_on(chat, preferences, services, entry, starter.as_mut(), ctx);
            }
        } else {
            let (slot, shared_chat) = docs.slot_and_shared_mut(tab.index);
            if let (Some(slot), Some(chat)) = (slot, shared_chat) {
                chat.disconnect_document(&mut slot.session, false);
                let entry = agents::pick_entry(&entries, chat.agent_id.as_deref(), &preferences.agent_default);
                super::connect_on(chat, preferences, services, entry, starter.as_mut(), ctx);
            }
        }
        agent_chat.control_starter = starter;
    } else {
        connect_active(app, ctx);
    }
}

#[cfg(target_arch = "wasm32")]
fn connect_shared_main(_app: &mut SolveApp, _tab: &Tab, _ctx: &egui::Context) {}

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

/// `assistant.send {prompt, document?, conversation?}`: send `prompt` to the selected conversation
/// on the tab: its turn starts now when ready, queues behind a running turn, and an Assistant that
/// is not running is started first. Refused while the person has messages waiting in it, while it
/// needs a sign-in, and for a non-owner tab when the shared conversation is addressed.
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
    let shared_owner = shared_owner_tab(app, &tabs);
    let tab = resolve(&tabs, q.document.as_ref())?;
    let target = resolve_conversation(shared, &tabs, tab, shared_owner, q.conversation, "assistant.send")?;
    let planned = with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, _| plan(chat)).ok_or_else(gone)??;
    let status = match planned {
        Plan::Start => "started",
        Plan::Pending => "queued",
        Plan::Hold => "waiting_for_agent",
        Plan::Connect => "connecting",
    };
    let connect = matches!(planned, Plan::Connect);
    let target_tab = (tab.active || target != WaitConversation::PerTab).then_some(tab.tab_id);
    super::sync_all_instructions(app);
    let at = with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, session| place(chat, session, target_tab, &planned, prompt))
        .ok_or_else(gone)?;
    if connect {
        match target {
            WaitConversation::Dedicated if tab.active && app.docs.viewing_dedicated => connect_active(app, ctx),
            WaitConversation::Dedicated if tab.active => connect_active_dedicated(app, ctx),
            WaitConversation::Dedicated => connect_background(app, tab.index, ctx),
            WaitConversation::SharedMain => connect_shared_main(app, tab, ctx),
            WaitConversation::PerTab if tab.active => connect_active(app, ctx),
            WaitConversation::PerTab => connect_background(app, tab.index, ctx),
        }
        with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, _| retract_if_failed(chat, at)).ok_or_else(gone)??;
    }
    let mut out = with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, session| info(chat, session, tab, shared, true))
        .ok_or_else(gone)?;
    put(&mut out, "status", json!(status));
    Ok(out)
}

/// `assistant.stop {document?, conversation?}`: stop the turn the selected conversation is working
/// on, as Stop does (what waits for approval is declined; messages queued meanwhile stay queued). A
/// prompt still waiting for the agent to start is taken back.
pub(crate) fn stop(app: &mut SolveApp, q: AssistantStop) -> Result<Value, String> {
    require_shown(app)?;
    let shared = app.preferences.agent_shared_session;
    let tabs = tabs(app);
    let shared_owner = shared_owner_tab(app, &tabs);
    let tab = resolve(&tabs, q.document.as_ref())?;
    let target = resolve_conversation(shared, &tabs, tab, shared_owner, q.conversation, "assistant.stop")?;
    let (stopping, dropped) = with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, _| match chat.state() {
        State::Busy => (true, false),
        State::Starting if chat.queued.is_some() => {
            let at = chat.queued.take().and_then(|(_, _, at, _, _)| at);
            drop_message(chat, at);
            (false, true)
        }
        _ => (false, false),
    })
    .ok_or_else(gone)?;
    if stopping {
        let is_displayed = match target {
            WaitConversation::Dedicated => tab.active && app.docs.viewing_dedicated,
            WaitConversation::SharedMain => !(app.docs.active_dedicated_chat && app.docs.viewing_dedicated),
            WaitConversation::PerTab => tab.active && !app.docs.active_dedicated_chat,
        };
        if is_displayed {
            cancel(app);
        } else {
            with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, _| cancel_on(chat)).ok_or_else(gone)?;
        }
    }
    let mut out = with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, session| info(chat, session, tab, shared, true))
        .ok_or_else(gone)?;
    put(&mut out, "stopped", json!(stopping));
    put(&mut out, "dropped_queued", json!(dropped));
    Ok(out)
}

/// Resolve an agent profile by id or display name (exact id, case-insensitive id, exact name,
/// case-insensitive name), refusing unknown or ambiguous names with the available entries listed.
fn resolve_agent<'a>(entries: &'a [agents::Entry], wanted: &str) -> Result<&'a agents::Entry, String> {
    let key = wanted.trim();
    if key.is_empty() {
        return Err("assistant.reset: `agent` must be a non-empty string".into());
    }
    let rules: [&dyn Fn(&agents::Entry) -> bool; 4] =
        [&|e| e.id == key, &|e| e.id.eq_ignore_ascii_case(key), &|e| e.name == key, &|e| e.name.eq_ignore_ascii_case(key)];
    for rule in rules {
        let hits: Vec<&agents::Entry> = entries.iter().filter(|e| rule(e)).collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Ok(*one),
            many => {
                let ids: Vec<&str> = many.iter().map(|e| e.id.as_str()).collect();
                return Err(format!("assistant.reset: `{}` matches {} agents ({}): name one by id", clip(key, 80), many.len(), ids.join(", ")));
            }
        }
    }
    if entries.is_empty() {
        return Err(format!("assistant.reset: unknown agent `{}`; no agents are configured", clip(key, 80)));
    }
    let available: Vec<String> = entries.iter().map(|e| if e.name == e.id { e.id.clone() } else { format!("{} ({})", e.id, e.name) }).collect();
    Err(format!("assistant.reset: unknown agent `{}`; available: {}", clip(key, 80), available.join(", ")))
}

/// Clear conversation history and state on `chat` (leaving the person's unsent composer draft,
/// picks and attachments untouched) and either switch to `switch_agent` or start a fresh session
/// on the live backend.
fn clear_conversation(
    chat: &mut AgentChat,
    session: &mut Session,
    running: bool,
    allow_paths: &[std::path::PathBuf],
    instructions: &str,
    switch_agent: Option<String>,
) {
    chat.confirm_new = false;
    #[cfg(not(target_arch = "wasm32"))]
    {
        chat.export_tools = None;
        chat.transcript_cache.clear();
    }
    chat.items.clear();
    chat.reset_scroll();
    chat.evicted_items = 0;
    chat.model_changes_shown = None;
    chat.all_selected = false;
    chat.times.clear();
    chat.turn_warning = None;
    chat.gallery = None;
    chat.chips_version += 1;
    chat.pending.clear();
    chat.by_path.clear();
    chat.pending_edit = None;
    chat.queued = None;
    chat.last = None;
    chat.unfinished = None;
    chat.steering = false;
    chat.stopped = false;
    chat.ended = None;
    chat.seen = None;
    chat.seen_design = None;
    chat.discard_end |= running;
    chat.model_revert = None;
    #[cfg(not(target_arch = "wasm32"))]
    {
        chat.api_service_tier = None;
        if let Some(b) = chat.backend.as_mut() {
            b.set_service_tier(agents::ServiceTier::Default);
        }
    }
    if let Some(new_agent) = switch_agent {
        let different = chat.agent_id.as_deref() != Some(new_agent.as_str()) || (!chat.running_id.is_empty() && chat.running_id != new_agent);
        chat.agent_id = Some(new_agent);
        if different {
            chat.disconnect_document(session, false);
            return;
        }
    }
    if matches!(chat.state(), State::Ready | State::Busy) {
        chat.restore_mode = Some(chat.mode.clone()).filter(|m| !m.is_empty());
        chat.state = Some(State::Starting);
        if let Some(b) = chat.backend.as_mut() {
            b.set_instructions(instructions);
            chat.synced_instructions = Some(instructions.to_owned());
            b.set_allow_paths(allow_paths);
            b.new_session();
        }
    } else if chat.backend.is_none() && matches!(chat.state(), State::Failed | State::Exited) {
        chat.state = Some(State::Off);
    }
    chat.clear_config();
}

/// `assistant.reset {document?, conversation?, agent?}` (#24085, #26674): stop any running turn
/// cleanly, clear the selected conversation to a fresh zero-context session (leaving the person's
/// unsent composer text, picks, attachments and the design geometry untouched), and optionally switch
/// its selected agent profile.
pub(crate) fn reset(app: &mut SolveApp, q: AssistantReset) -> Result<Value, String> {
    require_shown(app)?;
    let shared = app.preferences.agent_shared_session;
    let open = tabs(app);
    let shared_owner = shared_owner_tab(app, &open);
    let tab = resolve(&open, q.document.as_ref())?;
    let target = resolve_conversation(shared, &open, tab, shared_owner, q.conversation, "assistant.reset")?;
    let entries = agents::entries(app);
    let switch_agent = match q.agent.as_deref() {
        Some(wanted) => Some(resolve_agent(&entries, wanted)?.id.clone()),
        None => None,
    };
    let allow_paths = bridge_allow_paths(&app.preferences.agent_allowed_paths);
    let instructions = app.preferences.agent_instructions.clone();
    let default_agent = app.preferences.agent_default.clone();
    match (target, tab.active) {
        (WaitConversation::Dedicated, true) => {
            let active_viewing = app.docs.viewing_dedicated;
            let active_tab = app.docs.current_tab();
            let turn =
                if active_viewing { app.agent_chat.active_turn() } else { app.docs.active_tab_dedicated_chat.as_ref().and_then(|c| c.active_turn()) };
            if let Some(turn) = turn {
                app.chat_jobs.cancel_turn(&turn);
                for slot in app.docs.background_mut() {
                    slot.jobs.chat_jobs.cancel_turn(&turn);
                }
            }
            if active_viewing {
                let running = app.agent_chat.state() == State::Busy;
                if running {
                    cancel(app);
                }
                decline_all(app, "the chat was reset");
                end_turn(app);
                clear_conversation(&mut app.agent_chat, &mut app.session, running, &allow_paths, &instructions, switch_agent);
            } else if let Some(mut chat) = app.docs.active_tab_dedicated_chat.take() {
                let running = chat.state() == State::Busy;
                if running {
                    cancel_on(&mut chat);
                }
                decline_all_on(&mut chat, "the chat was reset");
                let working_tab = chat.target_tab().filter(|t| *t != active_tab);
                if let Some(target_tab) = working_tab
                    && let Some(slot) = app.docs.slot_for_tab_mut(target_tab)
                {
                    end_turn_on(&mut chat, &mut slot.session);
                    clear_conversation(&mut chat, &mut slot.session, running, &allow_paths, &instructions, switch_agent);
                    app.docs.active_tab_dedicated_chat = Some(chat);
                    crate::documents::release_background_forms_for_tab(app, target_tab);
                } else {
                    end_turn_on(&mut chat, &mut app.session);
                    clear_conversation(&mut chat, &mut app.session, running, &allow_paths, &instructions, switch_agent);
                    app.docs.active_tab_dedicated_chat = Some(chat);
                }
            }
        }
        (WaitConversation::Dedicated, false) => {
            let active_tab = app.docs.current_tab();
            let Some(mut chat) = app.docs.slot_mut(tab.index).map(|s| std::mem::take(&mut s.agent_chat)) else { return Err(gone()) };
            let running = chat.state() == State::Busy;
            if let Some(turn) = chat.active_turn() {
                app.chat_jobs.cancel_turn(&turn);
                for slot in app.docs.background_mut() {
                    slot.jobs.chat_jobs.cancel_turn(&turn);
                }
            }
            if running {
                cancel_on(&mut chat);
            }
            decline_all_on(&mut chat, "the chat was reset");
            let working_tab = chat.target_tab().unwrap_or(tab.tab_id);
            if working_tab == active_tab {
                end_turn_on(&mut chat, &mut app.session);
                clear_conversation(&mut chat, &mut app.session, running, &allow_paths, &instructions, switch_agent);
            } else if let Some(slot) = app.docs.slot_for_tab_mut(working_tab) {
                end_turn_on(&mut chat, &mut slot.session);
                clear_conversation(&mut chat, &mut slot.session, running, &allow_paths, &instructions, switch_agent);
            } else if let Some(slot) = app.docs.slot_mut(tab.index) {
                end_turn_on(&mut chat, &mut slot.session);
                clear_conversation(&mut chat, &mut slot.session, running, &allow_paths, &instructions, switch_agent);
            }
            if let Some(slot) = app.docs.slot_mut(tab.index) {
                slot.agent_chat = chat;
            }
            crate::documents::release_idle_background_forms(app);
        }
        (WaitConversation::SharedMain, _) | (WaitConversation::PerTab, true) => {
            let use_shared = target == WaitConversation::SharedMain;
            if use_shared && app.docs.active_dedicated_chat && app.docs.viewing_dedicated {
                let main_turn = app.docs.shared_agent_chat.as_ref().and_then(|c| c.active_turn());
                if let Some(turn) = main_turn.as_ref() {
                    app.chat_jobs.cancel_turn(turn);
                    for slot in app.docs.background_mut() {
                        slot.jobs.chat_jobs.cancel_turn(turn);
                    }
                }
                if tab.active {
                    let SolveApp { docs, session, .. } = app;
                    if let Some(chat) = docs.shared_agent_chat.as_deref_mut() {
                        let running = chat.state() == State::Busy;
                        if running {
                            cancel_on(chat);
                        }
                        decline_all_on(chat, "the chat was reset");
                        end_turn_on(chat, session);
                        clear_conversation(chat, session, running, &allow_paths, &instructions, switch_agent);
                    }
                } else {
                    let (slot, shared_chat) = app.docs.slot_and_shared_mut(tab.index);
                    let Some(slot) = slot else { return Err(gone()) };
                    if let Some(chat) = shared_chat {
                        let running = chat.state() == State::Busy;
                        if running {
                            cancel_on(chat);
                        }
                        decline_all_on(chat, "the chat was reset");
                        end_turn_on(chat, &mut slot.session);
                        clear_conversation(chat, &mut slot.session, running, &allow_paths, &instructions, switch_agent);
                    }
                }
            } else {
                let running = app.agent_chat.state() == State::Busy;
                let main_turn = app.agent_chat.active_turn();
                if running {
                    cancel(app);
                }
                decline_all(app, "the chat was reset");
                end_turn(app);
                if shared {
                    if let Some(turn) = main_turn.as_ref() {
                        app.chat_jobs.cancel_turn(turn);
                        for slot in app.docs.background_mut() {
                            slot.jobs.chat_jobs.cancel_turn(turn);
                        }
                    }
                } else {
                    app.chat_jobs.cancel_all();
                }
                if tab.active {
                    clear_conversation(&mut app.agent_chat, &mut app.session, running, &allow_paths, &instructions, switch_agent);
                } else {
                    let SolveApp { agent_chat, docs, .. } = app;
                    let Some(slot) = docs.slot_mut(tab.index) else { return Err(gone()) };
                    clear_conversation(agent_chat, &mut slot.session, running, &allow_paths, &instructions, switch_agent);
                }
            }
            if shared {
                crate::documents::release_idle_background_forms(app);
            }
        }
        (WaitConversation::PerTab, false) => {
            let Some(slot) = app.docs.slot_mut(tab.index) else { return Err(gone()) };
            let running = slot.agent_chat.state() == State::Busy;
            if running {
                cancel_on(&mut slot.agent_chat);
            }
            decline_all_on(&mut slot.agent_chat, "the chat was reset");
            end_turn_on(&mut slot.agent_chat, &mut slot.session);
            slot.jobs.chat_jobs.cancel_all();
            clear_conversation(&mut slot.agent_chat, &mut slot.session, running, &allow_paths, &instructions, switch_agent);
            crate::documents::release_idle_background_forms(app);
        }
    }
    let effective_agent = with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, _| {
        agents::pick_entry(&entries, chat.agent_id.as_deref(), &default_agent).map(|e| e.id).or_else(|| chat.agent_id.clone())
    })
    .flatten();
    let mut out = with_resolved_conversation(app, tab, q.conversation, target, shared, |chat, session| info(chat, session, tab, shared, true))
        .ok_or_else(gone)?;
    put(&mut out, "reset", json!(true));
    put(&mut out, "agent", json!(effective_agent));
    Ok(out)
}

/// Whether `chat` is actively running a turn or starting up without waiting on a person's approval.
fn is_running(chat: &AgentChat) -> bool {
    chat.waiting() == 0 && matches!(chat.state(), State::Busy | State::Starting)
}

/// Which conversation an accepted `assistant.wait` is bound to so opening or closing a Dedicated
/// assistant on the same tab cannot swap the waited-on conversation underneath a pending wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitConversation {
    SharedMain,
    Dedicated,
    PerTab,
}

impl WaitConversation {
    fn for_tab(shared: bool, tab: &Tab) -> Self {
        if tab.dedicated_chat {
            Self::Dedicated
        } else if shared {
            Self::SharedMain
        } else {
            Self::PerTab
        }
    }
}

/// Run `f` against the exact conversation identity bound when a wait was accepted; returns `None`
/// if that conversation no longer exists (e.g. Dedicated closed, or shared-session mode toggled).
fn with_wait_conversation<T>(
    app: &mut SolveApp,
    tab: &Tab,
    conversation: WaitConversation,
    f: impl FnOnce(&mut AgentChat, &mut Session) -> T,
) -> Option<T> {
    let shared = app.preferences.agent_shared_session;
    match conversation {
        WaitConversation::SharedMain => {
            if !shared {
                return None;
            }
            if tab.active {
                let SolveApp { agent_chat, docs, session, .. } = app;
                let main = if docs.active_dedicated_chat && docs.viewing_dedicated { docs.shared_agent_chat.as_deref_mut()? } else { agent_chat };
                Some(f(main, session))
            } else if app.docs.active_dedicated_chat && app.docs.viewing_dedicated {
                let (slot, shared_chat) = app.docs.slot_and_shared_mut(tab.index);
                Some(f(shared_chat?, &mut slot?.session))
            } else {
                let SolveApp { agent_chat, docs, .. } = app;
                let slot = docs.slot_mut(tab.index)?;
                Some(f(agent_chat, &mut slot.session))
            }
        }
        WaitConversation::Dedicated => {
            if !shared || !tab.dedicated_chat {
                return None;
            }
            if tab.active {
                let SolveApp { agent_chat, docs, session, .. } = app;
                let chat = if docs.viewing_dedicated { agent_chat } else { docs.active_tab_dedicated_chat.as_deref_mut()? };
                Some(f(chat, session))
            } else {
                let slot = app.docs.slot_mut(tab.index)?;
                if !slot.dedicated_chat {
                    return None;
                }
                Some(f(&mut slot.agent_chat, &mut slot.session))
            }
        }
        WaitConversation::PerTab => {
            if shared || tab.dedicated_chat {
                return None;
            }
            if tab.active {
                Some(f(&mut app.agent_chat, &mut app.session))
            } else {
                let slot = app.docs.slot_mut(tab.index)?;
                Some(f(&mut slot.agent_chat, &mut slot.session))
            }
        }
    }
}

/// What a deferred `assistant.wait` watches.
enum WaitTarget {
    Single { document_id: String, since: Option<u64>, limit: usize, summary_only: bool, include_model_summary: bool, conversation: WaitConversation },
    Many { targets: Vec<(String, WaitConversation)>, include_model_summary: bool },
}

/// An `assistant.wait` request waiting for an Assistant tab to settle, emit items past `since`,
/// ask for approval, close, or time out, without blocking the UI thread (#24085).
pub(crate) struct PendingWait {
    target: WaitTarget,
    deadline: web_time::Instant,
    scope: Option<vfs::PathScope>,
    reply: Sender<ControlResponse>,
    connection: Option<Weak<()>>,
    ticket: Arc<solidcraft_control::Ticket>,
}

/// Evaluate `target` right now. Returns `Some(result)` when the wait should complete (either
/// because a watched tab satisfied the wake condition or because `timed_out` is true).
fn eval_wait(app: &mut SolveApp, target: &WaitTarget, timed_out: bool) -> Option<Value> {
    let shared = app.preferences.agent_shared_session;
    let open = tabs(app);
    let shared_owner = shared_owner_tab(app, &open);
    match target {
        WaitTarget::Single { document_id, since, limit, summary_only, include_model_summary, conversation } => {
            let Some(tab) = open.iter().find(|t| t.document_id == *document_id) else {
                return Some(json!({
                    "timed_out": false,
                    "closed": true,
                    "document": document_id,
                    "document_id": document_id,
                }));
            };
            let closed_reply = || {
                json!({
                    "timed_out": false,
                    "closed": true,
                    "document": document_id,
                    "document_id": document_id,
                })
            };
            let own = match conversation {
                WaitConversation::SharedMain => shared_owner.is_none_or(|owner| tab.tab_id == owner),
                WaitConversation::Dedicated => tab.dedicated_chat,
                WaitConversation::PerTab => !shared && !tab.dedicated_chat,
            };
            let Some(result) = with_wait_conversation(app, tab, *conversation, |chat, session| {
                let running = is_running(chat);
                let has_new = since.is_some_and(|s| chat_total(chat) > s);
                let ready = !running || has_new;
                if !ready && !timed_out {
                    return None;
                }
                let snapshot_own = own || *conversation == WaitConversation::SharedMain || !running;
                let with_model = *include_model_summary || !running;
                let mut out = read_snapshot(chat, session, tab, shared, snapshot_own, *since, *limit, *summary_only, with_model);
                put(&mut out, "timed_out", json!(timed_out && !ready));
                put(&mut out, "closed", json!(false));
                put(&mut out, "awaiting_approval", json!(snapshot_own && chat.waiting() > 0));
                Some(out)
            }) else {
                return Some(closed_reply());
            };
            result
        }
        WaitTarget::Many { targets, include_model_summary } => {
            let mut entries = Vec::with_capacity(targets.len());
            let mut any_ready = false;
            for (doc_id, conversation) in targets {
                if let Some(tab) = open.iter().find(|t| t.document_id == *doc_id) {
                    let own = match conversation {
                        WaitConversation::SharedMain => shared_owner.is_none_or(|owner| tab.tab_id == owner),
                        WaitConversation::Dedicated => tab.dedicated_chat,
                        WaitConversation::PerTab => !shared && !tab.dedicated_chat,
                    };
                    let entry = with_wait_conversation(app, tab, *conversation, |chat, session| {
                        let running = is_running(chat);
                        let snapshot_own = own || *conversation == WaitConversation::SharedMain;
                        let awaiting = snapshot_own && chat.waiting() > 0;
                        let mut row = info(chat, session, tab, shared, snapshot_own);
                        put(&mut row, "closed", json!(false));
                        put(&mut row, "awaiting_approval", json!(awaiting));
                        if *include_model_summary {
                            put(&mut row, "model", model_summary(session));
                        }
                        (row, !running)
                    });
                    if let Some((row, ready)) = entry {
                        any_ready |= ready;
                        entries.push(row);
                    } else {
                        any_ready = true;
                        entries.push(json!({"document": doc_id, "document_id": doc_id, "closed": true}));
                    }
                } else {
                    any_ready = true;
                    entries.push(json!({"document": doc_id, "document_id": doc_id, "closed": true}));
                }
            }
            if !any_ready && !timed_out {
                return None;
            }
            Some(json!({
                "timed_out": timed_out && !any_ready,
                "shared_session": shared,
                "tabs": entries,
            }))
        }
    }
}

/// `assistant.wait {document?, documents?, conversation?, since?, timeout_ms?, limit?, summary_only?, include_model_summary?}`
/// (#24085, #26674): return at once (`Ok(Some(v))`) when the condition is already met or `timeout_ms` is
/// 0, else park the reply on `app.assistant_waits` (`Ok(None)`) to be completed on a later UI tick
/// without blocking egui.
pub(crate) fn wait(
    app: &mut SolveApp,
    ctx: &egui::Context,
    req: &ControlRequest,
    q: AssistantWait,
    scope: Option<vfs::PathScope>,
) -> Result<Option<Value>, String> {
    require_shown(app)?;
    let timeout_ms = q.timeout_ms.unwrap_or(DEFAULT_WAIT_TIMEOUT_MS);
    if timeout_ms > MAX_WAIT_TIMEOUT_MS {
        return Err(format!("assistant.wait: `timeout_ms` must be at most {MAX_WAIT_TIMEOUT_MS}"));
    }
    if q.document.is_some() && q.documents.is_some() {
        return Err("assistant.wait: give either `document` or `documents`, not both".into());
    }
    if q.documents.is_some() && q.since.is_some() {
        return Err("assistant.wait: `since` cannot be combined with `documents`".into());
    }
    let shared = app.preferences.agent_shared_session;
    let target = if let Some(docs) = q.documents {
        if docs.is_empty() || docs.len() > MAX_WAIT_DOCUMENTS {
            return Err(format!("assistant.wait: `documents` must contain 1 to {MAX_WAIT_DOCUMENTS} tabs"));
        }
        let open = tabs(app);
        let shared_owner = shared_owner_tab(app, &open);
        let mut targets: Vec<(String, WaitConversation)> = Vec::with_capacity(docs.len());
        for item in &docs {
            let tab = resolve(&open, Some(item))?;
            let conv = resolve_conversation(shared, &open, tab, shared_owner, q.conversation, "assistant.wait")?;
            if !targets.iter().any(|(id, _)| id == &tab.document_id) {
                targets.push((tab.document_id.clone(), conv));
            }
        }
        WaitTarget::Many { targets, include_model_summary: q.include_model_summary }
    } else {
        let open = tabs(app);
        let shared_owner = shared_owner_tab(app, &open);
        let tab = resolve(&open, q.document.as_ref())?;
        let conv = resolve_conversation(shared, &open, tab, shared_owner, q.conversation, "assistant.wait")?;
        let limit = q.limit.unwrap_or(DEFAULT_READ_LIMIT).clamp(1, MAX_READ_LIMIT);
        WaitTarget::Single {
            document_id: tab.document_id.clone(),
            since: q.since,
            limit,
            summary_only: q.summary_only,
            include_model_summary: q.include_model_summary,
            conversation: conv,
        }
    };
    if let Some(reply) = eval_wait(app, &target, timeout_ms == 0) {
        return Ok(Some(reply));
    }
    if app.assistant_waits.len() >= MAX_PENDING_WAITS {
        return Err(format!("assistant.wait: too many concurrent waits ({MAX_PENDING_WAITS})"));
    }
    let wait_duration = Duration::from_millis(timeout_ms);
    let deadline = web_time::Instant::now() + wait_duration;
    req.ticket.computing(false);
    let wake = ctx.clone();
    req.ticket.on_stop(move || wake.request_repaint());
    app.assistant_waits.push(PendingWait {
        target,
        deadline,
        scope,
        reply: req.reply.clone(),
        connection: req.connection.clone(),
        ticket: Arc::clone(&req.ticket),
    });
    ctx.request_repaint_after(wait_duration.min(WAIT_POLL_INTERVAL));
    Ok(None)
}

/// Check every parked `assistant.wait` request against the current tab states and deadlines.
pub(crate) fn poll_waits(app: &mut SolveApp, ctx: &egui::Context) {
    if app.assistant_waits.is_empty() {
        return;
    }
    poll_waits_at(app, ctx, web_time::Instant::now());
}

/// [`poll_waits`] at an explicit instant (tests advance the clock deterministically).
pub(crate) fn poll_waits_at(app: &mut SolveApp, ctx: &egui::Context, now: web_time::Instant) {
    if app.assistant_waits.is_empty() {
        return;
    }
    if let Err(error) = require_shown(app) {
        for wait in app.assistant_waits.drain(..) {
            if wait.ticket.back() {
                let _ = wait.reply.send(json!({"ok": false, "error": error}));
            }
        }
        return;
    }
    let pending = std::mem::take(&mut app.assistant_waits);
    let mut keep = Vec::with_capacity(pending.len());
    let mut soonest: Option<Duration> = None;
    for wait in pending {
        if wait.connection.as_ref().is_some_and(|c| c.strong_count() == 0) {
            wait.ticket.stop();
            continue;
        }
        if wait.ticket.is_cancelled() {
            let _ = wait.reply.send(crate::control_job::stopped_reply("`assistant.wait`", false));
            continue;
        }
        let timed_out = now >= wait.deadline;
        let ready = vfs::scoped(wait.scope.clone(), || eval_wait(app, &wait.target, timed_out));
        if let Some(result) = ready {
            if wait.ticket.back() {
                let _ = wait.reply.send(json!({"ok": true, "result": result}));
            } else {
                let _ = wait.reply.send(crate::control_job::stopped_reply("`assistant.wait`", false));
            }
            continue;
        }
        let left = wait.deadline.saturating_duration_since(now);
        soonest = Some(soonest.map_or(left, |s| s.min(left)));
        keep.push(wait);
    }
    app.assistant_waits = keep;
    if let Some(left) = soonest {
        ctx.request_repaint_after(left.min(WAIT_POLL_INTERVAL));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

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
        fn new_session(&mut self) {
            self.note("new_session".into());
        }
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
        let mut session = solidcraft_engine_app::session();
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
        send(app, ctx, AssistantSend { prompt: prompt.into(), document, conversation: None })
    }

    fn read_of(app: &mut SolveApp, document: Option<IdOrName>) -> Value {
        read(app, AssistantRead { document, ..Default::default() }).expect("the tab reads")
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-bridge-{name}-{}", std::process::id()));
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
        behind(&mut app).pending.push(Pending {
            text: "later".into(),
            image: false,
            context: Chips::default(),
            files: Vec::new(),
            quotes: Vec::new(),
            request: None,
        });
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
                vfs::scoped(scope(), || read(&mut app, AssistantRead { document: by(), ..Default::default() })),
                vfs::scoped(scope(), || send(&mut app, &ctx, AssistantSend { prompt: "hello".into(), document: by(), conversation: None })),
                vfs::scoped(scope(), || stop(&mut app, AssistantStop { document: by(), conversation: None })),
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
        let error = vfs::scoped(scope(), || read(&mut app, AssistantRead { document: doc(&id), ..Default::default() })).expect_err("refused");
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
            let error = read(&mut app, AssistantRead::default()).expect_err("no default");
            assert!(error.contains("no default Assistant tab") && !error.contains("shown-secret"), "{error}");
            assert!(send_to(&mut app, &ctx, None, "hello").is_err());
            assert!(stop(&mut app, AssistantStop { document: None, conversation: None }).is_err());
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
            off(read(&mut app, AssistantRead::default())),
            off(send_to(&mut app, &ctx, None, "hello")),
            off(stop(&mut app, AssistantStop { document: None, conversation: None })),
            off(reset(&mut app, AssistantReset { document: None, conversation: None, agent: None })),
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
        let stopped = stop(&mut app, AssistantStop { document: None, conversation: None }).expect("stopped");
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
        app.agent_chat.pending.push(Pending {
            text: "mine".into(),
            image: false,
            context: Chips::default(),
            files: Vec::new(),
            quotes: Vec::new(),
            request: None,
        });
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
            read(&mut app, AssistantRead { document: doc("Behind"), ..Default::default() }).expect_err("refused"),
            stop(&mut app, AssistantStop { document: doc("Behind"), conversation: None }).expect_err("refused"),
            reset(&mut app, AssistantReset { document: doc("Behind"), conversation: None, agent: None }).expect_err("refused"),
        ] {
            assert!(error.contains("Keep one chat across design tabs"), "{error}");
        }
        assert!(hidden.calls().is_empty() && behind(&mut app).items.is_empty());
        // The shown tab's is still reachable.
        assert_eq!(send_to(&mut app, &ctx, None, "hello").expect("sent")["status"], "started");
        assert_eq!(probe.calls(), ["prompt: hello"]);
    }

    #[test]
    fn shared_running_turn_stays_listed_and_readable_on_its_target_tab_after_tab_switch() {
        let (mut app, probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        app.session.doc_mut().name = "WorkTab".into();
        let _third = tab_behind(&mut app, "ThirdTab", None);
        let _other = tab_behind(&mut app, "OtherTab", None);
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).expect("work box");
        let work_doc_id = app.session.document_id.clone();
        let work_rev = app.session.design_revision();

        let started = send_to(&mut app, &ctx, None, "work").expect("turn starts on WorkTab");
        assert_eq!(started["status"], "started");
        assert_eq!(app.agent_chat.target_tab(), Some(app.docs.current_tab()));

        crate::documents::switch(&mut app, 1);
        assert_eq!(app.session.doc.name, "OtherTab");

        let listed = list(&mut app).expect("lists after switch");
        let tabs = listed["tabs"].as_array().expect("tabs");
        assert_eq!(tabs.len(), 3);
        let work_row = &tabs[0];
        let other_row = &tabs[1];
        let third_row = &tabs[2];
        assert_eq!(work_row["title"], "WorkTab", "{work_row}");
        assert_eq!(work_row["active"], false, "{work_row}");
        assert_eq!(work_row["running"], true, "{work_row}");
        assert_eq!(work_row["state"], "busy", "{work_row}");
        assert_eq!(work_row["connected"], true, "{work_row}");
        assert_eq!(work_row["revision"], work_rev, "{work_row}");
        assert_eq!(other_row["title"], "OtherTab", "{other_row}");
        assert_eq!(other_row["active"], true, "{other_row}");
        assert_eq!(other_row["running"], false, "{other_row}");
        assert_eq!(other_row["state"], "off", "{other_row}");
        assert_eq!(other_row["connected"], false, "{other_row}");
        assert_eq!(third_row["title"], "ThirdTab", "{third_row}");
        assert_eq!(third_row["active"], false, "{third_row}");
        assert_eq!(third_row["running"], false, "{third_row}");
        assert_eq!(third_row["state"], "off", "{third_row}");
        assert_eq!(third_row["connected"], false, "{third_row}");

        let snapshot = read_of(&mut app, doc("WorkTab"));
        assert_eq!(snapshot["document_id"], work_doc_id);
        assert_eq!(snapshot["running"], true);
        assert_eq!(snapshot["revision"], work_rev);
        assert!(snapshot["items"].as_array().is_some_and(|items| items.iter().any(|i| i["text"] == "work")));

        for target in [None, doc("OtherTab"), doc("ThirdTab")] {
            let err = read(&mut app, AssistantRead { document: target, ..Default::default() }).expect_err("wrong tab refused");
            assert!(err.contains("belongs to another tab") && err.contains("assistant.list") && !err.contains("leave `document` out"), "{err}");
        }
        for err in [
            send_to(&mut app, &ctx, doc("ThirdTab"), "hi").expect_err("third tab send refused"),
            stop(&mut app, AssistantStop { document: doc("ThirdTab"), conversation: None }).expect_err("third tab stop refused"),
            reset(&mut app, AssistantReset { document: doc("ThirdTab"), conversation: None, agent: None }).expect_err("third tab reset refused"),
            wait_req(&mut app, &ctx, AssistantWait { document: doc("ThirdTab"), ..empty_wait() }).0.expect_err("third tab wait refused"),
        ] {
            assert!(err.contains("belongs to another tab") && err.contains("assistant.list") && !err.contains("leave `document` out"), "{err}");
        }

        assert!(
            eval_wait(
                &mut app,
                &WaitTarget::Single {
                    document_id: work_doc_id.clone(),
                    since: None,
                    limit: DEFAULT_READ_LIMIT,
                    summary_only: false,
                    include_model_summary: false,
                    conversation: WaitConversation::SharedMain,
                },
                false,
            )
            .is_none(),
            "single wait on running target tab must keep waiting"
        );
        assert!(
            eval_wait(
                &mut app,
                &WaitTarget::Many { targets: vec![(work_doc_id.clone(), WaitConversation::SharedMain)], include_model_summary: false },
                false,
            )
            .is_none(),
            "multi-tab wait including running target tab must keep waiting"
        );

        let (wait_res, wait_rx) = wait_req(&mut app, &ctx, AssistantWait { document: doc("WorkTab"), ..empty_wait() });
        assert!(wait_res.expect("wait on running owner accepted").is_none());

        let stopped = stop(&mut app, AssistantStop { document: doc("WorkTab"), conversation: None }).expect("stop targets WorkTab");
        assert_eq!(stopped["stopped"], true, "{stopped}");
        assert_eq!(probe.calls(), ["prompt: work", "cancel"]);

        app.agent_chat.push(Item::Agent { thought: false, text: "Final reply on WorkTab".into() });
        app.agent_chat.push(Item::Changes {
            steps: 1,
            summary: vec!["+ Box1".into()],
            features: vec![1],
            revision: Revision::of(&Arc::new(1u8)),
            history: Revision::of(&Arc::new(2u8)),
            undone: false,
        });
        end_turn(&mut app);
        app.agent_chat.state = Some(State::Ready);

        poll_waits(&mut app, &ctx);
        let msg = wait_rx.try_recv().expect("accepted wait completes with snapshot");
        assert_eq!(msg["ok"], true, "{msg}");
        let waited = &msg["result"];
        assert_eq!(waited["document_id"], work_doc_id, "{waited}");
        assert_eq!(waited["state"], "ready", "{waited}");
        assert_eq!(waited["running"], false, "{waited}");
        assert_eq!(waited["timed_out"], false, "{waited}");
        assert_eq!(waited["closed"], false, "{waited}");
        assert!(waited["items"].as_array().is_some_and(|items| items.iter().any(|i| i["text"] == "Final reply on WorkTab")), "{waited}");
        assert!(waited["total"].as_u64() >= Some(3), "{waited}");
        assert_eq!(waited["next"], waited["total"], "{waited}");
        assert!(waited["changes"].as_array().is_some_and(|c| !c.is_empty()), "{waited}");
        assert_eq!(waited["model"]["bodies_count"], 1, "{waited}");
        assert_eq!(waited["model"]["document_revision"], work_rev, "{waited}");

        let fresh_err = wait_req(&mut app, &ctx, AssistantWait { document: doc("WorkTab"), ..empty_wait() })
            .0
            .expect_err("fresh non-owner wait rejected after turn ends");
        assert!(fresh_err.contains("belongs to the shown tab only"), "{fresh_err}");

        let after = list(&mut app).expect("lists after turn ends");
        assert_eq!(after["tabs"][0]["state"], "off", "{after}");
        assert_eq!(after["tabs"][1]["state"], "ready", "{after}");
    }

    /// Stop asks the agent to stop the running turn, on the shown tab and on one behind it, and
    /// does nothing to one that is idle.
    #[test]
    fn stop_cancels_the_running_turn_on_the_named_tab() {
        let (mut app, shown, ctx) = fixture();
        let hidden = tab_behind(&mut app, "Behind", None);
        let idle = stop(&mut app, AssistantStop { document: None, conversation: None }).expect("idle");
        assert_eq!((idle["stopped"].as_bool(), idle["dropped_queued"].as_bool()), (Some(false), Some(false)), "{idle}");
        assert!(shown.calls().is_empty());

        send_to(&mut app, &ctx, doc("Behind"), "work").expect("sent");
        let stopped = stop(&mut app, AssistantStop { document: doc("Behind"), conversation: None }).expect("stopped");
        assert_eq!(stopped["stopped"], true, "{stopped}");
        assert_eq!(hidden.calls(), ["prompt: work", "cancel"]);
        assert!(shown.calls().is_empty());
        assert!(behind(&mut app).stopped);

        send_to(&mut app, &ctx, None, "shown work").expect("sent");
        assert_eq!(stop(&mut app, AssistantStop { document: None, conversation: None }).expect("stopped")["stopped"], true);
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
        chat.push(Item::User {
            text: "Fillet it".into(),
            image: false,
            pictures: Vec::new(),
            context: Chips::default(),
            files: Vec::new(),
            quotes: Vec::new(),
        });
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
        let next = first["next"].as_u64();
        let second = read_with(&mut app, next, Some(3));
        assert_eq!(second["items"][0]["index"], 3, "{second}");
        // `since` also narrows the failures to the newer ones.
        let late = read_with(&mut app, Some(3), None);
        assert_eq!(late["failures"].as_array().map(Vec::len), Some(1), "{late}");
        assert_eq!(late["items"].as_array().map(Vec::len), Some(5));
        // Reading changes nothing in the conversation or the composer.
        assert_eq!(app.agent_chat.items.len(), 8);
    }

    fn read_with(app: &mut SolveApp, since: Option<u64>, limit: Option<usize>) -> Value {
        read(app, AssistantRead { since, limit, ..Default::default() }).expect("reads")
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
        for id in [
            "assistant.list",
            "assistant.read",
            "assistant.send",
            "assistant.stop",
            "assistant.reset",
            "assistant.wait",
            "assistant.approve",
            "assistant.permission",
        ] {
            assert!(solidcraft_engine_app::find_command(id).is_none(), "{id} is an engine command");
        }
        assert!(solidcraft_engine_app::command_specs().iter().all(|c| !c.id.starts_with("assistant.")));
    }

    fn wait_req(
        app: &mut SolveApp,
        ctx: &egui::Context,
        q: AssistantWait,
    ) -> (Result<Option<Value>, String>, std::sync::mpsc::Receiver<ControlResponse>) {
        let (req, rx) = ControlRequest::new("assistant.wait", json!({}));
        let scope = vfs::current_scope();
        (wait(app, ctx, &req, q, scope), rx)
    }

    fn empty_wait() -> AssistantWait {
        AssistantWait::default()
    }

    /// `assistant.wait` returns immediately when the tab is already idle, failed, exited,
    /// awaiting sign-in, or paused waiting for approval.
    #[test]
    fn wait_returns_immediately_when_idle_failed_or_awaiting_approval() {
        let (mut app, _probe, ctx) = fixture();
        for state in [State::Ready, State::Off, State::Failed, State::Exited, State::NeedsAuth] {
            app.agent_chat.state = Some(state);
            let (res, _rx) = wait_req(&mut app, &ctx, empty_wait());
            let reply = res.expect("wait succeeds").expect("returns immediately");
            assert_eq!(reply["timed_out"], false, "{state:?}: {reply}");
            assert_eq!(reply["closed"], false, "{state:?}: {reply}");
            assert_eq!(reply["awaiting_approval"], false, "{state:?}: {reply}");
            assert_eq!(reply["state"], state.id(), "{state:?}: {reply}");
            assert!(app.assistant_waits.is_empty());
        }

        // Busy, but paused waiting for the person to approve a permission: wakes immediately.
        app.agent_chat.state = Some(State::Busy);
        app.agent_chat.push(Item::Permission { key: 1, title: "Run shell command".into(), options: Vec::new(), answer: None, plan: None });
        let (res, _rx) = wait_req(&mut app, &ctx, empty_wait());
        let reply = res.expect("wait succeeds").expect("awaiting approval returns immediately");
        assert_eq!(reply["timed_out"], false, "{reply}");
        assert_eq!(reply["awaiting_approval"], true, "{reply}");
        assert_eq!(reply["waiting_approvals"].as_array().map(Vec::len), Some(1), "{reply}");
        assert!(app.assistant_waits.is_empty());
    }

    /// A running tab parks the `assistant.wait` reply without blocking and completes it on a
    /// later tick when the turn ends, pauses for approval, emits new items past `since`, or
    /// times out.
    #[test]
    fn wait_defers_while_running_and_completes_on_finish_approval_new_items_or_timeout() {
        // 1. Finishes on a later tick.
        let (mut app, _probe, ctx) = fixture();
        app.agent_chat.state = Some(State::Busy);
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { timeout_ms: Some(10_000), ..empty_wait() });
        assert!(res.expect("parked").is_none());
        assert_eq!(app.assistant_waits.len(), 1);
        assert!(rx.try_recv().is_err(), "still waiting while busy");

        app.agent_chat.push(Item::Agent { thought: false, text: "Done!".into() });
        app.agent_chat.state = Some(State::Ready);
        poll_waits(&mut app, &ctx);
        let reply = rx.try_recv().expect("completed after state became Ready");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["timed_out"], false, "{reply}");
        assert_eq!(reply["result"]["state"], "ready", "{reply}");
        assert_eq!(reply["result"]["items"][0]["text"], "Done!", "{reply}");
        assert!(app.assistant_waits.is_empty());

        // 2. Pauses for approval on a later tick while still Busy.
        app.agent_chat.state = Some(State::Busy);
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { timeout_ms: Some(10_000), ..empty_wait() });
        assert!(res.expect("parked").is_none());
        app.agent_chat.push(Item::Permission { key: 2, title: "Save part.sc".into(), options: Vec::new(), answer: None, plan: None });
        poll_waits(&mut app, &ctx);
        let reply = rx.try_recv().expect("completed when approval requested");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["timed_out"], false, "{reply}");
        assert_eq!(reply["result"]["awaiting_approval"], true, "{reply}");

        // 3. Emits new items past `since` while still Busy.
        let (mut app, _probe, ctx) = fixture();
        app.agent_chat.state = Some(State::Busy);
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { since: Some(0), timeout_ms: Some(10_000), ..empty_wait() });
        assert!(res.expect("parked").is_none());
        app.agent_chat.push(Item::Agent { thought: false, text: "Step 1".into() });
        poll_waits(&mut app, &ctx);
        let reply = rx.try_recv().expect("woke on new item past since");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["timed_out"], false, "{reply}");
        assert_eq!(reply["result"]["running"], true, "{reply}");
        assert_eq!(reply["result"]["items"].as_array().map(Vec::len), Some(1), "{reply}");

        // 4. Timeout expires while still Busy.
        let (mut app, _probe, ctx) = fixture();
        app.agent_chat.state = Some(State::Busy);
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { timeout_ms: Some(500), ..empty_wait() });
        assert!(res.expect("parked").is_none());
        let past = web_time::Instant::now() + Duration::from_secs(2);
        poll_waits_at(&mut app, &ctx, past);
        let reply = rx.try_recv().expect("timed out");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["timed_out"], true, "{reply}");
        assert_eq!(reply["result"]["running"], true, "{reply}");
        assert!(app.assistant_waits.is_empty());
    }

    /// Multi-tab `assistant.wait {documents: [...]}` wakes as soon as any watched tab finishes
    /// (or closes), and reports `timed_out: true` if all remain busy past `timeout_ms`.
    #[test]
    fn wait_multi_tab_wakes_when_one_tab_finishes_or_times_out() {
        let (mut app, _shown, ctx) = fixture();
        app.session.doc_mut().name = "Alpha".into();
        let _hidden = tab_behind(&mut app, "Beta", None);
        app.agent_chat.state = Some(State::Busy);
        behind(&mut app).state = Some(State::Busy);

        let docs = Some(vec![IdOrName::Name("Alpha".into()), IdOrName::Name("Beta".into())]);
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { documents: docs.clone(), timeout_ms: Some(10_000), ..empty_wait() });
        assert!(res.expect("parked").is_none());
        assert!(rx.try_recv().is_err());

        // Only Beta finishes: multi-tab wait wakes immediately.
        behind(&mut app).state = Some(State::Ready);
        poll_waits(&mut app, &ctx);
        let reply = rx.try_recv().expect("woke when Beta finished");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["timed_out"], false, "{reply}");
        let rows = reply["result"]["tabs"].as_array().expect("tabs");
        assert_eq!(rows.len(), 2, "{reply}");
        assert_eq!((rows[0]["title"].as_str(), rows[0]["running"].as_bool()), (Some("Alpha"), Some(true)));
        assert_eq!((rows[1]["title"].as_str(), rows[1]["running"].as_bool()), (Some("Beta"), Some(false)));

        // Both busy again: timeout expires.
        behind(&mut app).state = Some(State::Busy);
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { documents: docs.clone(), timeout_ms: Some(100), ..empty_wait() });
        assert!(res.expect("parked").is_none());
        poll_waits_at(&mut app, &ctx, web_time::Instant::now() + Duration::from_secs(1));
        let reply = rx.try_recv().expect("timed out");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["timed_out"], true, "{reply}");

        // Closing one watched tab wakes immediately with `closed: true` on that tab.
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { documents: docs, timeout_ms: Some(10_000), ..empty_wait() });
        assert!(res.expect("parked").is_none());
        crate::documents::close(&mut app, 1, true);
        poll_waits(&mut app, &ctx);
        let reply = rx.try_recv().expect("woke when Beta closed");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["timed_out"], false, "{reply}");
        assert_eq!(reply["result"]["tabs"][1]["closed"], true, "{reply}");
    }

    /// Hardening (#24085): a deferred startup failure (`Event::Error` or `Event::Exited` while
    /// `Starting`) clears `queued` so the tab is not wedged on subsequent `assistant.send` calls.
    #[test]
    fn deferred_startup_failure_clears_queued_prompt() {
        for event in [Event::Error("spawn failed".into()), Event::Exited { tail: vec!["boom".into()] }] {
            let (mut app, _probe, ctx) = app_starting();
            let held = send_to(&mut app, &ctx, None, "Make a bracket").expect("held while starting");
            assert_eq!(held["status"], "waiting_for_agent", "{held}");
            assert!(app.agent_chat.queued.is_some());

            app.agent_chat.on_event(event);
            assert_eq!(app.agent_chat.state(), State::Failed);
            assert!(app.agent_chat.queued.is_none(), "queued prompt must be cleared on startup failure");
            let listed = list(&mut app).expect("lists");
            assert_eq!(listed["tabs"][0]["queued"], 0, "{listed}");
            // Sending again is no longer blocked by "another message already waits".
            let retry = send_to(&mut app, &ctx, None, "Retry");
            assert!(retry.as_ref().err().is_none_or(|e| !e.contains("already waits")), "must not wedge after startup failure: {retry:?}");
        }
    }

    /// Hardening (#24085): once the transcript ring buffer evicts items past `MAX_ITEMS`, stale
    /// `since` cursors report `truncated: true` while non-evicted cursors keep monotonic indices.
    #[test]
    fn transcript_eviction_reports_truncation_and_keeps_monotonic_cursors() {
        let (mut app, _probe, ctx) = fixture();
        let cap = super::super::MAX_ITEMS;
        let dropped = (cap / 10) as u64;
        for i in 0..=cap {
            app.agent_chat.push(Item::Notice { text: format!("item-{i}"), error: false });
        }
        assert_eq!(app.agent_chat.evicted_items, dropped);
        let expected_total = (cap + 1) as u64;

        // Stale cursor before `evicted_items`: reports `truncated: true` and advances to `dropped`.
        let stale = read_with(&mut app, Some(5), Some(3));
        assert_eq!(stale["truncated"], true, "{stale}");
        assert_eq!(stale["total"], expected_total, "{stale}");
        assert_eq!(stale["since"], dropped, "{stale}");
        assert_eq!(stale["next"], dropped + 3, "{stale}");
        assert_eq!(stale["items"][0]["index"], dropped, "{stale}");
        assert_eq!(stale["items"][0]["text"], format!("item-{dropped}"), "{stale}");

        // Non-evicted cursor near the tail: `truncated: false` and exact monotonic indices.
        let recent_since = expected_total - 4;
        let recent = read_with(&mut app, Some(recent_since), Some(10));
        assert_eq!(recent["truncated"], false, "{recent}");
        assert_eq!(recent["since"], recent_since, "{recent}");
        assert_eq!(recent["next"], expected_total, "{recent}");
        assert_eq!(recent["items"].as_array().map(Vec::len), Some(4), "{recent}");
        assert_eq!(recent["items"][0]["index"], recent_since, "{recent}");

        // `assistant.wait` with a stale cursor also surfaces `truncated: true`.
        let (res, _rx) = wait_req(&mut app, &ctx, AssistantWait { since: Some(0), limit: Some(2), ..empty_wait() });
        let waited = res.expect("wait succeeds").expect("idle returns immediately");
        assert_eq!(waited["truncated"], true, "{waited}");
        assert_eq!(waited["since"], dropped, "{waited}");
        assert_eq!(waited["next"], dropped + 2, "{waited}");
    }

    /// `assistant.wait` rejects invalid parameter combinations and refuses when the Assistant is
    /// turned off.
    #[test]
    fn wait_rejects_invalid_params_and_ai_disabled() {
        let (mut app, _probe, ctx) = fixture();
        let bad_cases = [
            AssistantWait { document: doc("A"), documents: Some(vec![IdOrName::Name("A".into())]), ..empty_wait() },
            AssistantWait { documents: Some(vec![IdOrName::Name("A".into())]), since: Some(0), ..empty_wait() },
            AssistantWait { documents: Some(Vec::new()), ..empty_wait() },
            AssistantWait { documents: Some(vec![IdOrName::Name("A".into()); MAX_WAIT_DOCUMENTS + 1]), ..empty_wait() },
            AssistantWait { timeout_ms: Some(MAX_WAIT_TIMEOUT_MS + 1), ..empty_wait() },
            AssistantWait { document: doc("Missing"), ..empty_wait() },
        ];
        for q in bad_cases {
            let (res, _rx) = wait_req(&mut app, &ctx, q);
            assert!(res.is_err(), "expected invalid params to be refused");
        }
        assert!(app.assistant_waits.is_empty());

        app.preferences.ai_features = false;
        let (res, _rx) = wait_req(&mut app, &ctx, empty_wait());
        let error = res.expect_err("refused while AI is off");
        assert!(error.contains("Assistant is turned off"), "{error}");
    }

    /// `summary_only` strips intermediate tool-call noise while keeping the latest assistant
    /// reply, error notices and pending approvals; `include_model_summary` (and settled
    /// `assistant.wait` replies) include compact model counts and failed features (#24085).
    #[test]
    fn read_and_wait_support_summary_only_and_model_summary() {
        let (mut app, _probe, ctx) = fixture();
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).expect("a box");
        let broken = app.session.model.results.first_mut().expect("a feature");
        broken.error = Some("Shell thickness invalid".into());
        let broken_id = broken.id;

        let chat = &mut app.agent_chat;
        chat.push(Item::User {
            text: "Build housing".into(),
            image: false,
            pictures: Vec::new(),
            context: Chips::default(),
            files: Vec::new(),
            quotes: Vec::new(),
        });
        chat.push(Item::Agent { thought: true, text: "thinking...".into() });
        chat.push(Item::Tool {
            id: "t1".into(),
            title: "solid.box".into(),
            kind: "execute".into(),
            status: Some(ToolStatus::Completed),
            input: Some(json!({"command": "solid.box"})),
            output: Some("ok".into()),
        });
        chat.push(Item::Agent { thought: false, text: "Intermediate note".into() });
        chat.push(Item::Tool {
            id: "t2".into(),
            title: "solid.shell".into(),
            kind: "execute".into(),
            status: Some(ToolStatus::Completed),
            input: Some(json!({"command": "solid.shell"})),
            output: Some("ok".into()),
        });
        chat.push(Item::Notice { text: "Shell warning".into(), error: true });
        chat.push(Item::Agent { thought: false, text: "Final summary reply".into() });
        chat.push(Item::Permission { key: 9, title: "Export STL".into(), options: Vec::new(), answer: None, plan: None });

        // Default read: full transcript, no `model` key unless requested.
        let full = read_of(&mut app, None);
        assert_eq!(full["items"].as_array().map(Vec::len), Some(8), "{full}");
        assert!(full.get("model").is_none(), "{full}");

        // Compact read + model summary: skips user/thought/tools/earlier agent message.
        let compact = read(&mut app, AssistantRead { summary_only: true, include_model_summary: true, ..Default::default() }).expect("reads");
        assert_eq!(compact["summary_only"], true, "{compact}");
        assert_eq!(compact["next"], 8, "{compact}");
        let items = compact["items"].as_array().expect("items");
        assert_eq!(items.len(), 3, "{compact}");
        assert_eq!((items[0]["index"].as_u64(), items[0]["kind"].as_str()), (Some(5), Some("notice")));
        assert_eq!((items[1]["index"].as_u64(), items[1]["text"].as_str()), (Some(6), Some("Final summary reply")));
        assert_eq!((items[2]["index"].as_u64(), items[2]["kind"].as_str()), (Some(7), Some("permission")));
        let model = &compact["model"];
        assert_eq!(model["document_revision"], compact["revision"], "{model}");
        assert_eq!(model["bodies_count"], 1, "{model}");
        assert_eq!(model["features_count"], 1, "{model}");
        assert_eq!(model["failed_features"].as_array().map(Vec::len), Some(1), "{model}");
        assert_eq!(
            (model["failed_features"][0]["id"].as_u64(), model["failed_features"][0]["error"].as_str()),
            (Some(broken_id), Some("Shell thickness invalid"))
        );

        // Settled `assistant.wait` with `summary_only: true` automatically includes `model`.
        let (res, _rx) = wait_req(&mut app, &ctx, AssistantWait { summary_only: true, ..empty_wait() });
        let waited = res.expect("wait succeeds").expect("settled returns immediately");
        assert_eq!(waited["summary_only"], true, "{waited}");
        assert_eq!(waited["items"].as_array().map(Vec::len), Some(3), "{waited}");
        assert_eq!(waited["model"]["features_count"], 1, "{waited}");
        assert_eq!(waited["model"]["bodies_count"], 1, "{waited}");
    }

    /// `assistant.reset` stops a running turn, clears conversation items/evicted cursor/queues
    /// while leaving composer text and design geometry untouched, switches configured agents by
    /// id or display name, and refuses unknown agent names with the available list (#24085).
    #[test]
    fn reset_clears_conversation_switches_agent_and_refuses_unknown_agent() {
        let (mut app, probe, ctx) = fixture();
        app.preferences.agents.push(agents::AgentConfig { id: "agent-a".into(), name: "Fast Coder".into(), ..Default::default() });
        app.preferences.agents.push(agents::AgentConfig { id: "agent-b".into(), name: "Deep Reviewer".into(), ..Default::default() });
        app.agent_chat.agent_id = Some("agent-a".into());
        app.agent_chat.running_id = "agent-a".into();
        app.agent_chat.input = "keep my unsent draft".into();
        app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).expect("a box");

        send_to(&mut app, &ctx, None, "First task").expect("started");
        app.agent_chat.evicted_items = 200;
        app.agent_chat.pending.push(Pending {
            text: "queued".into(),
            image: false,
            context: Chips::default(),
            files: Vec::new(),
            quotes: Vec::new(),
            request: None,
        });

        // Unknown agent is refused atomically, listing available agents, without clearing state.
        let err = reset(&mut app, AssistantReset { document: None, conversation: None, agent: Some("missing-agent".into()) })
            .expect_err("unknown agent refused");
        assert!(err.contains("unknown agent `missing-agent`") && err.contains("agent-a") && err.contains("Deep Reviewer"), "{err}");
        assert_eq!(app.agent_chat.state(), State::Busy);
        assert!(!app.agent_chat.items.is_empty());

        // Reset without switching agent: cancels active turn, clears history/queues/eviction,
        // starts a fresh backend session, leaves composer draft and design geometry untouched.
        let reply = reset(&mut app, AssistantReset { document: None, conversation: None, agent: None }).expect("reset succeeds");
        assert_eq!(reply["reset"], true, "{reply}");
        assert_eq!(reply["agent"], "agent-a", "{reply}");
        assert!(app.agent_chat.items.is_empty());
        assert_eq!(app.agent_chat.evicted_items, 0);
        assert!(app.agent_chat.pending.is_empty());
        assert!(app.agent_chat.queued.is_none());
        assert_eq!(app.agent_chat.input, "keep my unsent draft");
        assert_eq!(app.session.doc.features.len(), 1, "design geometry untouched");
        assert!(probe.calls().iter().any(|c| c == "cancel"), "{:?}", probe.calls());
        assert!(probe.calls().iter().any(|c| c == "new_session"), "{:?}", probe.calls());

        // Reset switching agent by display name: disconnects old backend and updates agent_id.
        let switched =
            reset(&mut app, AssistantReset { document: None, conversation: None, agent: Some("Deep Reviewer".into()) }).expect("switch succeeds");
        assert_eq!(switched["reset"], true, "{switched}");
        assert_eq!(switched["agent"], "agent-b", "{switched}");
        assert_eq!(app.agent_chat.agent_id.as_deref(), Some("agent-b"));
        assert!(app.agent_chat.backend.is_none(), "old backend disconnected on agent switch");
        assert_eq!(app.agent_chat.state(), State::Off);

        // Background tab reset leaves active tab untouched.
        let hidden = tab_behind(&mut app, "Behind", None);
        send_to(&mut app, &ctx, doc("Behind"), "bg task").expect("bg started");
        app.agent_chat.push(Item::Notice { text: "keep active".into(), error: false });
        let bg = reset(&mut app, AssistantReset { document: doc("Behind"), conversation: None, agent: Some("agent-a".into()) }).expect("bg reset");
        assert_eq!((bg["reset"].as_bool(), bg["agent"].as_str()), (Some(true), Some("agent-a")), "{bg}");
        assert!(behind(&mut app).items.is_empty());
        assert!(hidden.calls().iter().any(|c| c == "cancel"));
        assert_eq!(app.agent_chat.items.len(), 1, "active tab untouched");
    }

    /// A wait accepted on Main stays bound to Main even if the user opens an idle Dedicated
    /// conversation on the same tab; and a wait accepted on Dedicated reports `closed: true` if
    /// Dedicated is closed while the tab stays open.
    #[test]
    fn wait_stays_bound_to_accepted_conversation_across_dedicated_open_and_close() {
        let (mut app, _probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        app.agent_chat.state = Some(State::Busy);
        let (res, rx) = wait_req(&mut app, &ctx, AssistantWait { timeout_ms: Some(10_000), ..empty_wait() });
        assert!(res.expect("parked").is_none());

        // Opening an idle Dedicated assistant on the same tab must not complete Main's wait.
        crate::agent_chat::open_dedicated_chat(&mut app, None);
        app.agent_chat.state = Some(State::Ready);
        poll_waits(&mut app, &ctx);
        assert!(rx.try_recv().is_err(), "Main wait must not wake from newly opened idle Dedicated");

        // Starting a wait on the Dedicated conversation while it is Busy, then closing Dedicated,
        // reports `closed: true` instead of returning Main's state.
        app.agent_chat.state = Some(State::Busy);
        let (ded_res, ded_rx) = wait_req(&mut app, &ctx, AssistantWait { timeout_ms: Some(10_000), ..empty_wait() });
        assert!(ded_res.expect("dedicated wait parked").is_none());
        crate::agent_chat::close_dedicated_chat(&mut app);
        poll_waits(&mut app, &ctx);
        let ded_reply = ded_rx.try_recv().expect("closing Dedicated must wake its wait as closed");
        assert_eq!(ded_reply["ok"], true, "{ded_reply}");
        assert_eq!(ded_reply["result"]["closed"], true, "{ded_reply}");
        assert!(rx.try_recv().is_err(), "Main is still Busy so Main's wait stays parked");

        // Once Main becomes Ready, Main's wait completes cleanly.
        app.agent_chat.state = Some(State::Ready);
        poll_waits(&mut app, &ctx);
        let main_reply = rx.try_recv().expect("Main wait completes once Main settles");
        assert_eq!(main_reply["ok"], true, "{main_reply}");
        assert_eq!(main_reply["result"]["closed"], false, "{main_reply}");
        assert_eq!(main_reply["result"]["state"], "ready", "{main_reply}");
    }

    #[test]
    fn dedicated_with_shared_pref_toggled_off_still_handles_omitted_read_send_stop_reset() {
        let (mut app, _main_probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        crate::agent_chat::open_dedicated_chat(&mut app, None);
        let ded_probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(ded_probe.clone()));
        app.agent_chat.state = Some(State::Ready);

        // Simulate unchecking "Keep one chat across design tabs" before OK/Apply closes dedicated tabs.
        app.preferences.agent_shared_session = false;
        let sent = send(&mut app, &ctx, AssistantSend { prompt: "still dedicated".into(), document: None, conversation: None })
            .expect("omitted send continues routing to open dedicated chat");
        assert_eq!(sent["status"], "started", "{sent}");
        assert_eq!(ded_probe.calls(), ["prompt: still dedicated"]);

        let snap =
            read(&mut app, AssistantRead { conversation: None, ..Default::default() }).expect("omitted read continues reading open dedicated chat");
        assert!(snap["items"].as_array().unwrap().iter().any(|i| i["text"] == "still dedicated"), "{snap}");

        let stopped =
            stop(&mut app, AssistantStop { document: None, conversation: None }).expect("omitted stop continues stopping open dedicated chat");
        assert_eq!(stopped["stopped"], true, "{stopped}");
        assert_eq!(ded_probe.calls(), ["prompt: still dedicated", "cancel"]);

        let cleared = reset(&mut app, AssistantReset { document: None, conversation: None, agent: None })
            .expect("omitted reset clears and reports open dedicated chat without error");
        assert_eq!(cleared["reset"], true, "{cleared}");
        let after = read(&mut app, AssistantRead { conversation: None, ..Default::default() }).expect("read after reset");
        assert_eq!(after["items"].as_array().map(Vec::len), Some(0), "{after}");
    }

    #[test]
    fn conversation_selector_routes_read_between_main_and_dedicated() {
        let (mut app, main_probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        app.session.doc_mut().name = "Shown".into();

        let no_ded = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Dedicated), ..Default::default() })
            .expect_err("absent dedicated read refused");
        assert!(no_ded.contains("no dedicated assistant"), "{no_ded}");

        crate::agent_chat::open_dedicated_chat(&mut app, None);
        let ded_probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(ded_probe.clone()));
        app.agent_chat.state = Some(State::Ready);

        send(&mut app, &ctx, AssistantSend { prompt: "main note".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        send(&mut app, &ctx, AssistantSend { prompt: "ded note".into(), document: None, conversation: Some(ConversationParam::Dedicated) }).unwrap();
        assert_eq!(main_probe.calls(), ["prompt: main note"]);
        assert_eq!(ded_probe.calls(), ["prompt: ded note"]);

        // View 1: Dedicated shown.
        let main_in_ded_view = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Main), ..Default::default() }).unwrap();
        assert!(main_in_ded_view["items"].as_array().unwrap().iter().any(|i| i["text"] == "main note"));
        assert!(!main_in_ded_view["items"].as_array().unwrap().iter().any(|i| i["text"] == "ded note"));
        let ded_in_ded_view = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Dedicated), ..Default::default() }).unwrap();
        assert!(ded_in_ded_view["items"].as_array().unwrap().iter().any(|i| i["text"] == "ded note"));

        // View 2: Main shown.
        crate::agent_chat::switch_chat_view(&mut app, false);
        let ded_in_main_view = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Dedicated), ..Default::default() }).unwrap();
        assert!(ded_in_main_view["items"].as_array().unwrap().iter().any(|i| i["text"] == "ded note"));
        let main_in_main_view = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Main), ..Default::default() }).unwrap();
        assert!(main_in_main_view["items"].as_array().unwrap().iter().any(|i| i["text"] == "main note"));
    }

    #[test]
    fn conversation_selector_routes_send_between_main_and_dedicated_and_connects_shared_main() {
        let (mut app, main_probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;

        let no_ded = send(&mut app, &ctx, AssistantSend { prompt: "hi".into(), document: None, conversation: Some(ConversationParam::Dedicated) })
            .expect_err("absent dedicated send refused");
        assert!(no_ded.contains("no dedicated assistant"), "{no_ded}");

        crate::agent_chat::open_dedicated_chat(&mut app, None);
        let ded_probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(ded_probe.clone()));
        app.agent_chat.state = Some(State::Ready);

        // Sending "main" connects parked Main when State::Off via `connect_shared_main` without touching Dedicated.
        if let Some(main) = app.docs.shared_agent_chat.as_deref_mut() {
            main.backend = None;
            main.state = Some(State::Off);
        }
        let err = send(&mut app, &ctx, AssistantSend { prompt: "wake main".into(), document: None, conversation: Some(ConversationParam::Main) })
            .expect_err("connect attempt on parked Main with no installed agent fails cleanly");
        assert!(err.contains("could not start"), "{err}");
        assert_eq!(app.agent_chat.state(), State::Ready);
        assert!(app.agent_chat.items.is_empty());
        assert_eq!(app.docs.shared_agent_chat.as_ref().and_then(|c| c.picking), Some(true));

        // Restore ready backend on parked Main and send to both independently.
        if let Some(main) = app.docs.shared_agent_chat.as_deref_mut() {
            main.backend = Some(Box::new(main_probe.clone()));
            main.state = Some(State::Ready);
        }
        let s_main =
            send(&mut app, &ctx, AssistantSend { prompt: "for main".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        assert_eq!(s_main["status"], "started");
        let s_ded =
            send(&mut app, &ctx, AssistantSend { prompt: "for dedicated".into(), document: None, conversation: Some(ConversationParam::Dedicated) })
                .unwrap();
        assert_eq!(s_ded["status"], "started");
        assert_eq!(main_probe.calls(), ["prompt: for main"]);
        assert_eq!(ded_probe.calls(), ["prompt: for dedicated"]);
    }

    #[test]
    fn conversation_selector_routes_stop_between_main_and_dedicated() {
        let (mut app, main_probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;

        let no_ded = stop(&mut app, AssistantStop { document: None, conversation: Some(ConversationParam::Dedicated) })
            .expect_err("absent dedicated stop refused");
        assert!(no_ded.contains("no dedicated assistant"), "{no_ded}");

        crate::agent_chat::open_dedicated_chat(&mut app, None);
        let ded_probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(ded_probe.clone()));
        app.agent_chat.state = Some(State::Ready);

        // 1. Both Busy in Dedicated view: stop "main" stops parked Main, leaving displayed Dedicated Busy.
        send(&mut app, &ctx, AssistantSend { prompt: "m1".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        send(&mut app, &ctx, AssistantSend { prompt: "d1".into(), document: None, conversation: Some(ConversationParam::Dedicated) }).unwrap();
        let stop_m = stop(&mut app, AssistantStop { document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        assert_eq!(stop_m["stopped"], true);
        assert_eq!(main_probe.calls(), ["prompt: m1", "cancel"]);
        assert_eq!(ded_probe.calls(), ["prompt: d1"]);
        assert_eq!(app.agent_chat.state(), State::Busy);

        // 2. Stop displayed "dedicated" in Dedicated view.
        let stop_d = stop(&mut app, AssistantStop { document: None, conversation: Some(ConversationParam::Dedicated) }).unwrap();
        assert_eq!(stop_d["stopped"], true);
        assert_eq!(ded_probe.calls(), ["prompt: d1", "cancel"]);

        // 3. Switch to Main view: stop "main" stops displayed Main via `cancel(app)` without stopping parked Dedicated.
        crate::agent_chat::switch_chat_view(&mut app, false);
        app.agent_chat.state = Some(State::Ready);
        if let Some(d) = app.docs.active_tab_dedicated_chat.as_deref_mut() {
            d.state = Some(State::Ready);
        }
        send(&mut app, &ctx, AssistantSend { prompt: "m2".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        send(&mut app, &ctx, AssistantSend { prompt: "d2".into(), document: None, conversation: Some(ConversationParam::Dedicated) }).unwrap();
        let stop_m_view = stop(&mut app, AssistantStop { document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        assert_eq!(stop_m_view["stopped"], true);
        assert_eq!(main_probe.calls().iter().filter(|c| *c == "cancel").count(), 2);
        assert_eq!(ded_probe.calls().iter().filter(|c| *c == "cancel").count(), 1);
    }

    #[test]
    fn conversation_selector_routes_reset_for_main_and_dedicated_in_both_views() {
        let (mut app, main_probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;

        let no_ded = reset(&mut app, AssistantReset { document: None, conversation: Some(ConversationParam::Dedicated), agent: None })
            .expect_err("absent dedicated reset refused");
        assert!(no_ded.contains("no dedicated assistant"), "{no_ded}");

        crate::agent_chat::open_dedicated_chat(&mut app, None);
        let ded_probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(ded_probe.clone()));
        app.agent_chat.state = Some(State::Ready);

        // 1. Dedicated view shown: `reset` "main" clears parked Main while Dedicated stays intact.
        send(&mut app, &ctx, AssistantSend { prompt: "m1".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        send(&mut app, &ctx, AssistantSend { prompt: "d1".into(), document: None, conversation: Some(ConversationParam::Dedicated) }).unwrap();
        let rst_main_in_ded = reset(&mut app, AssistantReset { document: None, conversation: Some(ConversationParam::Main), agent: None }).unwrap();
        assert_eq!(rst_main_in_ded["reset"], true);
        assert!(main_probe.calls().iter().any(|c| c == "cancel"));
        let m_after = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Main), ..Default::default() }).unwrap();
        assert_eq!(m_after["items"].as_array().map(Vec::len), Some(0));
        let d_still = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Dedicated), ..Default::default() }).unwrap();
        assert!(d_still["items"].as_array().unwrap().iter().any(|i| i["text"] == "d1"));

        // 2. Main view shown: `reset` "main" clears displayed Main, and `reset` "dedicated" clears parked Dedicated.
        crate::agent_chat::switch_chat_view(&mut app, false);
        app.agent_chat.state = Some(State::Ready);
        send(&mut app, &ctx, AssistantSend { prompt: "m2".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        let rst_main_in_main = reset(&mut app, AssistantReset { document: None, conversation: Some(ConversationParam::Main), agent: None }).unwrap();
        assert_eq!(rst_main_in_main["reset"], true);
        let m_after2 = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Main), ..Default::default() }).unwrap();
        assert_eq!(m_after2["items"].as_array().map(Vec::len), Some(0));

        let rst_ded = reset(&mut app, AssistantReset { document: None, conversation: Some(ConversationParam::Dedicated), agent: None }).unwrap();
        assert_eq!(rst_ded["reset"], true);
        assert!(ded_probe.calls().iter().any(|c| c == "cancel"));
        let d_after = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Dedicated), ..Default::default() }).unwrap();
        assert_eq!(d_after["items"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn conversation_selector_routes_wait_single_and_multi_tab_independently() {
        let (mut app, main_probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        app.session.doc_mut().name = "Shown".into();

        let no_ded = wait_req(&mut app, &ctx, AssistantWait { conversation: Some(ConversationParam::Dedicated), ..empty_wait() })
            .0
            .expect_err("absent dedicated wait refused");
        assert!(no_ded.contains("no dedicated assistant"), "{no_ded}");

        crate::agent_chat::open_dedicated_chat(&mut app, None);
        let ded_probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(ded_probe));
        app.agent_chat.state = Some(State::Ready);

        send(&mut app, &ctx, AssistantSend { prompt: "main wait".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        let (w_main, rx_main) =
            wait_req(&mut app, &ctx, AssistantWait { conversation: Some(ConversationParam::Main), timeout_ms: Some(10_000), ..empty_wait() });
        assert!(w_main.expect("parked Main wait").is_none());

        app.agent_chat.state = Some(State::Busy);
        let (w_ded, rx_ded) =
            wait_req(&mut app, &ctx, AssistantWait { conversation: Some(ConversationParam::Dedicated), timeout_ms: Some(10_000), ..empty_wait() });
        assert!(w_ded.expect("parked Dedicated wait").is_none());

        // Toggling views keeps each wait pinned to the conversation it started on.
        crate::agent_chat::switch_chat_view(&mut app, false);
        app.agent_chat.state = Some(State::Ready);
        poll_waits(&mut app, &ctx);
        let main_done = rx_main.try_recv().expect("Main wait settles");
        assert!(main_done["result"]["items"].as_array().unwrap().iter().any(|i| i["text"] == "main wait"));
        assert!(rx_ded.try_recv().is_err(), "Dedicated is still Busy");
        if let Some(d) = app.docs.active_tab_dedicated_chat.as_deref_mut() {
            d.state = Some(State::Ready);
        }
        poll_waits(&mut app, &ctx);
        let _ = rx_ded.try_recv().expect("Dedicated wait settles");

        // Multi-tab `documents`: "dedicated" watches multiple dedicated tabs; "main" refuses two distinct tabs.
        let mut bg = Session::default();
        bg.doc_mut().name = "Other".into();
        crate::documents::open_tab(&mut app, bg).unwrap();
        crate::agent_chat::open_dedicated_chat(&mut app, None);
        let behind_probe = Probe::default();
        app.agent_chat.backend = Some(Box::new(behind_probe.clone()));
        app.agent_chat.state = Some(State::Busy);
        crate::documents::switch(&mut app, 0);

        let docs = vec![IdOrName::Name("Shown".into()), IdOrName::Name("Other".into())];
        let (many_ded, _) = wait_req(
            &mut app,
            &ctx,
            AssistantWait { documents: Some(docs.clone()), conversation: Some(ConversationParam::Dedicated), timeout_ms: Some(0), ..empty_wait() },
        );
        let many = many_ded.expect("multi-tab dedicated ok").expect("immediate");
        assert_eq!(many["tabs"].as_array().map(Vec::len), Some(2));
        assert_eq!(many["tabs"][1]["running"], true);

        let (many_main_err, _) = wait_req(
            &mut app,
            &ctx,
            AssistantWait { documents: Some(docs), conversation: Some(ConversationParam::Main), timeout_ms: Some(0), ..empty_wait() },
        );
        let err = many_main_err.expect_err("two tabs cannot both own Main");
        assert!(err.contains("Keep one chat across design tabs"), "{err}");

        // A tab behind with a Dedicated conversation: "main" is refused there, "dedicated" reads, stops and resets its own.
        let not_owner = read(&mut app, AssistantRead { document: doc("Other"), conversation: Some(ConversationParam::Main), ..Default::default() })
            .expect_err("a tab behind does not own Main, even with a Dedicated conversation");
        assert!(not_owner.contains("Keep one chat across design tabs"), "{not_owner}");
        let behind = read(&mut app, AssistantRead { document: doc("Other"), conversation: Some(ConversationParam::Dedicated), ..Default::default() })
            .expect("dedicated read on a tab behind");
        assert_eq!(behind["dedicated_chat"], true, "{behind}");
        let stopped = stop(&mut app, AssistantStop { document: doc("Other"), conversation: Some(ConversationParam::Dedicated) })
            .expect("dedicated stop on a tab behind");
        assert_eq!(stopped["stopped"], true, "{stopped}");
        assert_eq!(behind_probe.calls(), ["cancel"]);
        let cleared = reset(&mut app, AssistantReset { document: doc("Other"), conversation: Some(ConversationParam::Dedicated), agent: None })
            .expect("dedicated reset on a tab behind");
        assert_eq!(cleared["reset"], true, "{cleared}");
        let _ = main_probe;
    }

    #[test]
    fn conversation_selector_enforces_main_ownership_across_all_methods() {
        let (mut app, _main_probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        app.session.doc_mut().name = "OwnerTab".into();
        let mut bg = Session::default();
        bg.doc_mut().name = "OtherTab".into();
        crate::documents::open_tab_behind(&mut app, bg).unwrap();

        // 1. Shown OwnerTab owns Main: non-owner OtherTab refuses `conversation: "main"` on all five methods.
        for err in [
            read(&mut app, AssistantRead { document: doc("OtherTab"), conversation: Some(ConversationParam::Main), ..Default::default() })
                .expect_err("read"),
            send(&mut app, &ctx, AssistantSend { prompt: "x".into(), document: doc("OtherTab"), conversation: Some(ConversationParam::Main) })
                .expect_err("send"),
            stop(&mut app, AssistantStop { document: doc("OtherTab"), conversation: Some(ConversationParam::Main) }).expect_err("stop"),
            reset(&mut app, AssistantReset { document: doc("OtherTab"), conversation: Some(ConversationParam::Main), agent: None })
                .expect_err("reset"),
            wait_req(&mut app, &ctx, AssistantWait { document: doc("OtherTab"), conversation: Some(ConversationParam::Main), ..empty_wait() })
                .0
                .expect_err("wait"),
        ] {
            assert!(err.contains("Keep one chat across design tabs"), "{err}");
        }

        // 2. OwnerTab starts a Main turn and user switches to OtherTab: now OtherTab refuses `conversation: "main"`
        // because background OwnerTab owns the running Main turn.
        send(&mut app, &ctx, AssistantSend { prompt: "bg main".into(), document: None, conversation: Some(ConversationParam::Main) }).unwrap();
        crate::documents::switch(&mut app, 1);
        for err in [
            read(&mut app, AssistantRead { conversation: Some(ConversationParam::Main), ..Default::default() }).expect_err("read shown non-owner"),
            send(&mut app, &ctx, AssistantSend { prompt: "x".into(), document: None, conversation: Some(ConversationParam::Main) })
                .expect_err("send shown non-owner"),
            stop(&mut app, AssistantStop { document: None, conversation: Some(ConversationParam::Main) }).expect_err("stop shown non-owner"),
            reset(&mut app, AssistantReset { document: None, conversation: Some(ConversationParam::Main), agent: None })
                .expect_err("reset shown non-owner"),
            wait_req(&mut app, &ctx, AssistantWait { conversation: Some(ConversationParam::Main), ..empty_wait() })
                .0
                .expect_err("wait shown non-owner"),
        ] {
            assert!(err.contains("running Assistant turn belongs to another tab"), "{err}");
        }
    }

    #[test]
    fn conversation_selector_respects_vfs_scope_with_explicit_conversation() {
        let root = scratch("selector-scope");
        let (inside, outside) = (root.join("inside"), root.join("outside"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let (open, secret) = (inside.join("open.sc"), outside.join("secret.sc"));
        std::fs::write(&open, b"{}").unwrap();
        std::fs::write(&secret, b"{}").unwrap();

        let (mut app, _probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        app.session.doc_mut().name = "Shown".into();
        app.session.path = Some(open.to_string_lossy().into_owned());
        let _ = tab_behind(&mut app, "Hidden", Some(&secret.to_string_lossy()));

        let scope = Some(vfs::PathScope::new([inside]));
        vfs::scoped(scope, || {
            for conv in [ConversationParam::Main, ConversationParam::Dedicated] {
                for err in [
                    read(&mut app, AssistantRead { document: doc("Hidden"), conversation: Some(conv), ..Default::default() }).expect_err("read"),
                    send(&mut app, &ctx, AssistantSend { prompt: "x".into(), document: doc("Hidden"), conversation: Some(conv) }).expect_err("send"),
                    stop(&mut app, AssistantStop { document: doc("Hidden"), conversation: Some(conv) }).expect_err("stop"),
                    reset(&mut app, AssistantReset { document: doc("Hidden"), conversation: Some(conv), agent: None }).expect_err("reset"),
                    wait_req(&mut app, &ctx, AssistantWait { document: doc("Hidden"), conversation: Some(conv), ..empty_wait() })
                        .0
                        .expect_err("wait"),
                ] {
                    assert!(err.contains("no Assistant tab matches") && !err.contains("secret.sc"), "{err}");
                }
            }
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn conversation_selector_handles_non_shared_mode_errors_and_routing() {
        let (mut app, _probe, ctx) = fixture();
        app.preferences.agent_shared_session = true;
        crate::agent_chat::open_dedicated_chat(&mut app, None);
        app.preferences.agent_shared_session = false;

        // 1. In non-shared mode with `tab.dedicated_chat == true`, explicit "dedicated" AND "main" hit their dedicated errors.
        let ded_err = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Dedicated), ..Default::default() })
            .expect_err("dedicated rejected in non-shared mode");
        assert!(ded_err.contains("no dedicated assistant"), "{ded_err}");
        let main_err = read(&mut app, AssistantRead { conversation: Some(ConversationParam::Main), ..Default::default() })
            .expect_err("main rejected on dedicated tab in non-shared mode");
        assert!(main_err.contains("no main conversation while Keep one chat across design tabs is off"), "{main_err}");

        // 2. Normal non-shared tab accepts `"main"` to drive its per-tab conversation.
        let (mut plain, _plain_probe, plain_ctx) = fixture();
        plain.preferences.agent_shared_session = false;
        send(&mut plain, &plain_ctx, AssistantSend { prompt: "per tab".into(), document: None, conversation: Some(ConversationParam::Main) })
            .expect("main works on regular tab when shared sessions are off");
        let snap = read(&mut plain, AssistantRead { conversation: Some(ConversationParam::Main), ..Default::default() })
            .expect("reads per-tab conversation");
        assert!(snap["items"].as_array().unwrap().iter().any(|i| i["text"] == "per tab"), "{snap}");
        let _ = ctx;
    }
}
