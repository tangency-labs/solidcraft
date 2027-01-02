//! Agent chat: a side panel that talks to a coding agent the user already has (Claude Code,
//! Codex, Antigravity, OpenCode, …) over the Agent Client Protocol, and gives that agent
//! SolidCraft's MCP server, bridged to this window, as its way to read and change the open design
//! (docs/agent-chat.md, docs/design/in-app-agent-chat.md).
//!
//! Desktop only: the agent is a child process. Off unless turned on in Preferences. SolidCraft
//! never handles the agent's credentials: an agent that needs a login says so, and the panel
//! shows the agent's own login command for the user to run.
//!
//! - `backend.rs`: the [`backend::ChatBackend`] seam; `acp_client.rs` is the ACP backend.
//! - `gate.rs`: what the agent's tool requests may do (run, ask the user first, or never).
//! - `panel.rs`: the panel itself (docking, minimising, the picker, the conversation).
//! - `times.rs`: when each item came in, and how long the agent has been working.
//! - Here: the conversation, turns (each one undoes as one step), and the requests waiting for
//!   Allow or Deny.

// The web build shows only a note: the process side is desktop only.
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]

pub mod acp;
#[cfg(not(target_arch = "wasm32"))]
mod acp_client;
pub mod agents;
#[cfg(not(target_arch = "wasm32"))]
mod api_client;
pub mod attach;
pub mod backend;
pub(crate) mod bridge;
pub mod context;
#[cfg(not(target_arch = "wasm32"))]
pub mod discover;
mod entity_links;
#[cfg(not(target_arch = "wasm32"))]
mod export;
pub mod gate;
#[cfg(not(target_arch = "wasm32"))]
mod history;
mod hole_review;
mod markdown;
mod markdown_view;
pub(crate) mod overview;
mod panel;
#[cfg(not(target_arch = "wasm32"))]
pub mod paste;
mod pills;
#[cfg(not(target_arch = "wasm32"))]
mod process;
mod select_all;
pub mod settings;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod store;
pub mod summary;
pub(crate) mod tab_status;
mod times;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use serde_json::{Value, json};

use context::Context;

pub use crate::undo_merge::UndoMark;
use crate::undo_merge::merge_undo;
use crate::{ControlRequest, SolveApp};
use backend::{ChatBackend, Event, PermissionOption, PromptPart, ToolStatus};
use solidcraft_ui_text::tr_by_id;

pub(crate) const HOLE_REVIEW_COMMAND: &str = hole_review::COMMAND;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use panel::finish_native_window;
pub(crate) use panel::finish_shared;
pub(crate) use panel::owns_keyboard_input;
pub(crate) use panel::prepare_shared;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use panel::request_export;
pub(crate) use panel::request_new_chat;
pub use panel::reveal;
pub(crate) use panel::shared_content;
pub use panel::show;
pub use panel::tip as panel_tip;
pub use panel::toggle;
pub use panel::toggle_shortcut;
pub(crate) use panel::tool_space;
use solidcraft_ui_text::tr;

/// Most entries kept in the conversation; older ones are dropped.
const MAX_ITEMS: usize = 2000;
/// Longest message sent.
const MAX_PROMPT: usize = 100_000;
/// Said with each message while the open design keeps notes (`design_notes.record`, #33142).
const NOTE_THE_REASON: &str = "[This design keeps notes of its changes. If you change it for this message, run design_notes.add once when you are done, with text: what you decided and why, in one or two sentences. What was asked and what changed is recorded without you.]";
/// Room kept in a message for the files' names and the words around their text.
const FILE_NAMES_ROOM: usize = 2_000;
/// How long a request waits for Allow or Deny before it is declined (the agent's MCP server gives
/// up on a request after five minutes).
const APPROVAL_TIMEOUT_MS: f64 = 240_000.0;
/// Size of the picture of the view sent with a message.
const VIEW_IMAGE: (u32, u32) = (960, 600);
/// A picture kept for the user to open later, at most this big.
const MAX_PICTURE_BYTES: usize = 4 << 20;
/// A tool call's arguments kept for its card, at most this big (as JSON text).
const MAX_TOOL_INPUT: usize = 64 << 10;
/// Most characters from a plan step shown above the conversation.
const MAX_STAGE_CHARS: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Starting,
    Ready,
    Busy,
    NeedsAuth,
    Exited,
    /// The agent never got ready: none to start, it could not start, or it ended while starting.
    /// Connect reads Retry.
    Failed,
}

impl State {
    fn id(self) -> &'static str {
        match self {
            State::Off => "off",
            State::Starting => "starting",
            State::Ready => "ready",
            State::Busy => "busy",
            State::NeedsAuth => "auth",
            State::Exited => "exited",
            State::Failed => "failed",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        tr_by_id(match self {
            State::Off => "ui.agent_chat_state_off",
            State::Starting => "ui.agent_chat_state_starting",
            State::Ready => "ui.agent_chat_state_ready",
            State::Busy => "ui.agent_chat_state_busy",
            State::NeedsAuth => "ui.agent_chat_state_auth",
            State::Exited => "ui.agent_chat_state_exited",
            State::Failed => "ui.agent_chat_state_failed",
        })
    }
    /// Whether the header offers Stop: only while a turn (or the start of the agent) can be
    /// stopped. An idle, connected agent has nothing to stop.
    #[cfg_attr(not(test), allow(dead_code))]
    fn shows_stop(self) -> bool {
        matches!(self, State::Starting | State::Busy)
    }
    /// Whether the agent's own sign-in label is shown: only when it needs a login. An agent that
    /// is connected and signed in may still report a stale "not logged in" label.
    fn shows_auth_status(self) -> bool {
        self == State::NeedsAuth
    }
    fn running(self) -> bool {
        matches!(self, State::Starting | State::Ready | State::Busy | State::NeedsAuth)
    }
}

/// A picture shown with a message: what the agent got (a picture of the view, or a file the user
/// attached) as the encoded bytes it was sent in (PNG, JPEG, GIF, WebP…), and a note shown with it
/// (the file's name). The thumbnail and the viewer share one texture, decoded off the window
/// thread the first time the picture is drawn.
#[derive(Clone)]
pub struct Picture {
    bytes: Arc<Vec<u8>>,
    note: String,
    /// The picture of the view that Attach view sends, not a file.
    view: bool,
    decode: Arc<Decode>,
}

/// A picture's decoding: started once, and the texture (`None`: not a picture) once it is in.
#[derive(Default)]
struct Decode {
    started: std::sync::atomic::AtomicBool,
    texture: std::sync::OnceLock<Option<egui::TextureHandle>>,
}

/// How a picture can be drawn now.
#[cfg(not(target_arch = "wasm32"))]
pub enum Shown {
    /// Still being decoded: a repaint comes when it is in.
    Loading,
    Ready(egui::TextureHandle),
    /// The bytes are not a picture the app can read.
    Failed,
}

impl Picture {
    pub fn new(bytes: Vec<u8>, note: impl Into<String>) -> Self {
        Self::shared(Arc::new(bytes), note, false)
    }

    fn shared(bytes: Arc<Vec<u8>>, note: impl Into<String>, view: bool) -> Self {
        Self { bytes, note: note.into(), view, decode: Arc::default() }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn from_stored(bytes: Vec<u8>, note: String, view: bool) -> Self {
        Self::shared(Arc::new(bytes), note, view)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn note(&self) -> &str {
        &self.note
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn is_view(&self) -> bool {
        self.view
    }

    /// The picture as a texture, decoded in the background on first use.
    #[cfg(not(target_arch = "wasm32"))]
    fn texture(&self, ctx: &egui::Context) -> Shown {
        use std::sync::atomic::Ordering;
        if let Some(done) = self.decode.texture.get() {
            return done.clone().map_or(Shown::Failed, Shown::Ready);
        }
        if !self.decode.started.swap(true, Ordering::AcqRel) {
            let (bytes, decode, ctx) = (Arc::clone(&self.bytes), Arc::clone(&self.decode), ctx.clone());
            let spawned = std::thread::Builder::new().name("agent-chat-picture".into()).spawn(move || {
                let texture = decode_picture(&bytes).map(|image| ctx.load_texture("sc_agent_chat_picture", image, egui::TextureOptions::LINEAR));
                let _ = decode.texture.set(texture);
                ctx.request_repaint();
            });
            if spawned.is_err() {
                let _ = self.decode.texture.set(None);
                return Shown::Failed;
            }
        }
        Shown::Loading
    }
}

/// Decode a picture in any format the app reads, within limits (it came through the attachment
/// checks already; a hostile header still can't ask for gigabytes here).
#[cfg(not(target_arch = "wasm32"))]
fn decode_picture(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let rgba = solidcraft_engine::render::image_orientation::decode_upright(reader).ok()?.0.to_rgba8();
    let size = [usize::try_from(rgba.width()).ok()?, usize::try_from(rgba.height()).ok()?];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} bytes, {:?})", self.bytes.len(), self.note)
    }
}

/// Which chips point at things that are no longer in the design (shown struck through), worked out
/// again when the design or the chips change, or a section's cut face they name comes or goes.
#[derive(Default)]
pub struct Gone {
    /// The design (session, address and revision) and the chips' version the flags below are for.
    key: Option<(u64, usize, u64, u64)>,
    /// Per sent message (its place in the conversation): a flag per chip.
    pub sent: std::collections::HashMap<usize, Vec<bool>>,
    /// A flag per pill in the box (parallel to [`AgentChat::pills`]): one of its items has gone.
    pub pills: Vec<bool>,
    /// Per queued message, in the same order as its context items.
    pending: Vec<Vec<bool>>,
    /// Which composer pills include an unresolved body vertex.
    historical: Vec<bool>,
    /// The chips that name a cut face, which [`crate::cut_face`] looks for in the design as it is,
    /// each with whether the flags above count it as gone.
    cuts: Vec<(context::Entry, bool)>,
}

/// A pick placed in the message being written: its marker `«n: label»` is in the box, this is what
/// it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Pill {
    pub id: u32,
    pub label: String,
    pub context: Context,
}

/// A quoted excerpt from an Assistant reply, kept beside the composer or on a sent/queued
/// message so the box and transcript show a compact pill while hover and sending carry the full
/// quoted text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotePill {
    pub id: u32,
    pub label: String,
    pub full_text: String,
}

/// The viewer: the pictures of one message, and the one shown.
#[derive(Clone, Debug)]
pub struct Gallery {
    pictures: Vec<Picture>,
    at: usize,
}

/// The design at one moment, as the host hands it to the chat. The chat keeps it and compares it
/// with the design open now by identity (the very same design, not an equal one), and never reads
/// it; only the host that made it gets the design back (#13438).
#[derive(Clone)]
pub struct Revision(Arc<dyn std::any::Any + Send + Sync>);

impl Revision {
    /// The host's `design` as it is now; the revision keeps it alive.
    pub fn of<T: std::any::Any + Send + Sync>(design: &Arc<T>) -> Self {
        Self(design.clone())
    }
    /// Whether this is the very `design`.
    pub fn is<T: std::any::Any + Send + Sync>(&self, design: &Arc<T>) -> bool {
        std::ptr::addr_eq(Arc::as_ptr(&self.0), Arc::as_ptr(design))
    }
    /// Whether both are the same design.
    pub fn same(&self, other: &Revision) -> bool {
        std::ptr::addr_eq(Arc::as_ptr(&self.0), Arc::as_ptr(&other.0))
    }
    /// The design, for the host that made the revision; `None` when it is not a `T`.
    pub fn get<T: std::any::Any + Send + Sync>(&self) -> Option<Arc<T>> {
        self.0.clone().downcast().ok()
    }
}

impl std::fmt::Debug for Revision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Revision({:p})", Arc::as_ptr(&self.0).cast::<()>())
    }
}

#[derive(Clone, Debug)]
pub enum Item {
    User {
        text: String,
        image: bool,
        /// The view's picture, kept once it is taken (when the agent starts on the message).
        pictures: Vec<Picture>,
        /// What was selected or picked in the model when it was sent ("Attach selection", Pick context).
        context: Context,
        /// The names of the files that went with it.
        files: Vec<String>,
        /// Quoted passages from Assistant replies referenced by quote pills in `text`.
        quotes: Vec<QuotePill>,
    },
    Agent {
        thought: bool,
        text: String,
    },
    Tool {
        id: String,
        title: String,
        kind: String,
        status: Option<ToolStatus>,
        /// The arguments it was called with, when the agent says (shown under Details, and read
        /// for the card's summary, #1457).
        input: Option<Value>,
        output: Option<String>,
    },
    Plan(Vec<(String, String)>),
    /// The agent asks before running something of its own (its options, its words); `plan`: the
    /// plan it asks the user to approve, shown with the question.
    Permission {
        key: u64,
        title: String,
        options: Vec<PermissionOption>,
        answer: Option<String>,
        plan: Option<String>,
    },
    /// A request of the agent's that SolidCraft holds for the user (files, replacing the design,
    /// or any change while the mode is "ask"); `tool`: what "Always allow" remembers.
    Approval {
        id: u64,
        title: String,
        tool: String,
        answer: Option<bool>,
    },
    /// A message's changes, merged into one undo step; `summary`: concise diff lines against the
    /// design before the turn, `revision`: the design right after it, `history`: the undo history
    /// right after it ([`UndoMark::revision`]).
    Changes {
        steps: usize,
        summary: Vec<String>,
        features: Vec<u64>,
        revision: Revision,
        history: Revision,
        undone: bool,
    },
    Notice {
        text: String,
        error: bool,
    },
}

/// The chat keeps an [`UndoMark`] as a [`Revision`] ([`UndoMark::revision`]) and never reads it;
/// the host compares it with the history, since a section step leaves the design as it was.
impl UndoMark {
    /// `undo` as it is now, as the chat keeps it.
    pub fn revision(undo: &[solidcraft_engine::Snapshot]) -> Revision {
        Revision::of(&Arc::new(Self::of(undo)))
    }

    /// Whether `mark` ([`UndoMark::revision`]) is where `undo` is now.
    fn reached(mark: &Revision, undo: &[solidcraft_engine::Snapshot]) -> bool {
        mark.get::<UndoMark>().is_some_and(|m| m.is_at(undo))
    }

    /// The history a message's changes in `items` left, while `undo` is still there.
    pub(crate) fn current(items: &[Item], undo: &[solidcraft_engine::Snapshot]) -> Option<Revision> {
        items.iter().rev().find_map(|item| match item {
            Item::Changes { history, undone: false, .. } if Self::reached(history, undo) => Some(history.clone()),
            _ => None,
        })
    }
}

/// The message being answered: what undo and the limits need.
struct Turn {
    /// Deferred requests stop being valid when this turn ends or its tab is left.
    active: Arc<std::sync::atomic::AtomicBool>,
    /// In shared-session mode (`agent_shared_session`), the stable tab id (`Documents::active_tab` /
    /// `DocSlot::tab`) this turn acts on so browsing other tabs routes work back here.
    target_tab: Option<u64>,
    /// The design and the undo history ([`UndoMark::revision`]) before it.
    start: Revision,
    start_undo: Revision,
    /// The latest feature definitions written by admitted tools on the named design.
    feature_changes: (String, HashMap<u64, solidcraft_engine::doc::Feature>),
    /// Requests that ran commands, and requests of any kind.
    changes: u32,
    requests: u32,
    limit_told: bool,
    /// Identical gate refusals shown during this turn.
    refusals: HashMap<String, u32>,
    tools_available: bool,
    tool_called: bool,
    replied: bool,
    edit_requested: bool,
    label: String,
    /// What was asked, for the design's notes (#33142): the user's own words, cut to what an entry
    /// keeps ([`typed_request`], carried with the message: [`Outgoing`], [`Pending::request`]).
    request: String,
    /// The features and user parameters the agent's own requests changed in this turn (by id, by
    /// name), for the design's notes: changes the user made by hand meanwhile are not the turn's.
    made_features: HashSet<u64>,
    made_params: HashSet<String>,
    /// The notes the agent wrote in this turn (`design_notes.add`): its reasons, which join the turn's
    /// own entry when it ends. By id and time: an id is free again once its note is deleted.
    made_notes: HashSet<(u64, u64)>,
    /// The notes of this turn's time that others wrote: seen in the design, or in a step of its
    /// history, before one of the agent's requests. One that Undo or Redo brings back stays theirs.
    other_notes: HashSet<(u64, u64)>,
    /// When it was sent, and when the agent last said or did something (ms since the epoch).
    began: f64,
    heard: f64,
    /// The first running step from this turn's latest plan update.
    current_stage: Option<String>,
    /// The tool call that can undo its own steps, while it runs.
    call: Option<Undoable>,
}

/// A tool call of several steps (a script, a batch) by the checkpoint it began with: what may be
/// undone without a question when the user stops it (#39579).
#[derive(Clone, Debug)]
struct Undoable {
    /// Which call ([`backend::ChatBackend::tool_call`]).
    call: u64,
    checkpoint: u64,
    /// One the call took just before, of the same design (Conjure's, around a batch): its way back
    /// again once `checkpoint` is used up.
    outer: Option<u64>,
    /// The list that holds the checkpoint (`Session::checkpoint_list`): each open design numbers
    /// its own, and one that takes another's place in a tab keeps them.
    list: u64,
    /// The design as the call's latest request left it.
    seen: Seen,
    /// Its requests that changed the design.
    steps: usize,
    /// Something else changed the design since the checkpoint.
    changed_meanwhile: bool,
    /// It asked to go back and was refused for that change.
    refused: bool,
}

/// What going back to a checkpoint would change: the design and the Form being edited.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    revision: u64,
    form: Option<(u64, u64)>,
}

impl Seen {
    fn of(session: &mut solidcraft_engine::Session) -> Self {
        Self { revision: session.design_revision(), form: session.form_revision() }
    }
}

impl Undoable {
    fn is_in(&self, session: &solidcraft_engine::Session) -> bool {
        session.checkpoint_list() == self.list
    }

    /// Let the request with these `params` take the design back, or forget the checkpoint. Not
    /// when anyone else changed the design since: that change would go too. A script can work on
    /// a design in another tab: [`refuses_going_back`] looks at the one the request runs on, when
    /// this chat is that tab's too (`shared`); else no other tab's checkpoint is the call's.
    fn go_back(&mut self, session: &mut solidcraft_engine::Session, params: &mut Value, shared: bool) -> bool {
        if params["params"]["forget"] == true {
            let named = params.get("document").filter(|named| !named.is_null());
            return shared || named.is_none_or(|named| *named == json!(session.document_id));
        }
        self.changed_meanwhile |= self.is_in(session) && Seen::of(session) != self.seen;
        let expected = json!(self.seen.revision);
        if self.changed_meanwhile || params["params"].get("expected_revision").is_some_and(|own| *own != expected) {
            self.refused = self.changed_meanwhile;
            return false;
        }
        params["params"]["expected_revision"] = expected;
        true
    }
}

/// `active` is the message `chat` is on.
fn is_own_turn(chat: &AgentChat, active: Option<&Arc<std::sync::atomic::AtomicBool>>) -> bool {
    active.is_some_and(|active| {
        active.load(std::sync::atomic::Ordering::Relaxed) && chat.turn.as_ref().is_some_and(|turn| Arc::ptr_eq(active, &turn.active))
    })
}

/// Right before `req` runs on `session`: why it may not after all, when it takes back or forgets
/// what a stopped call began with. It was let through a while ago, maybe with another tab's design
/// in view: this one has to be the call's own, without a change of anyone else's.
pub(crate) fn refuses_going_back(chat: &mut AgentChat, session: &mut solidcraft_engine::Session, req: &ControlRequest) -> Option<String> {
    let to = gate::goes_back(&req.method, &req.params)?;
    if !is_own_turn(chat, req.chat_turn.as_ref()) {
        return None;
    }
    let halted = chat.stopped || chat.steering;
    let backend = chat.backend.as_ref()?;
    let c = chat.turn.as_mut()?.call.as_mut().filter(|c| c.checkpoint == to)?;
    if !(backend.call_left_behind(c.call) || halted && backend.tool_call() == Some(c.call)) {
        return None;
    }
    if !c.is_in(session) {
        return Some(format!("{} the checkpoint is another design's", solidcraft_control::NOT_RUN));
    }
    if req.params["params"]["forget"] != true {
        c.changed_meanwhile |= Seen::of(session) != c.seen;
        if c.changed_meanwhile {
            c.refused = true;
            return Some(format!("{} the design was changed in the meantime", solidcraft_control::NOT_RUN));
        }
    }
    None
}

/// `req` ran on `session` and answered `reply`: the first checkpoint a call takes is the one it
/// can go back to. Only one it asked for, by the number it was given. One held right after it, before
/// any step, is of the same design: the call goes back to that one, and has the first again after it.
pub(crate) fn checkpoint_taken(chat: &mut AgentChat, session: &mut solidcraft_engine::Session, req: &ControlRequest, reply: &Value) {
    if !gate::takes_checkpoint(&req.method, &req.params) || !is_own_turn(chat, req.chat_turn.as_ref()) {
        return;
    }
    let Some(call) = chat.backend.as_ref().and_then(|b| b.tool_call()) else { return };
    let Some(checkpoint) = reply["result"]["checkpoint"].as_u64().filter(|id| session.checkpoints().any(|held| held == *id)) else { return };
    let (list, seen) = (session.checkpoint_list(), Seen::of(session));
    let Some(turn) = chat.turn.as_mut() else { return };
    if let Some(c) = turn.call.as_mut().filter(|c| c.call == call) {
        let same_design = c.list == list && c.steps == 0 && !c.changed_meanwhile && c.seen == seen;
        if same_design && c.outer.is_none() && reply["result"]["held"] == true {
            c.outer = Some(std::mem::replace(&mut c.checkpoint, checkpoint));
        }
        return;
    }
    let new = Undoable { call, checkpoint, outer: None, list, seen, steps: 0, changed_meanwhile: false, refused: false };
    if let Some(earlier) = turn.call.replace(new) {
        chat.leave_behind(earlier);
    }
}

/// Before a request of the chat's own tools runs on `session`: the call it is part of, when that
/// session holds the checkpoint a call began with.
fn before_step(chat: &mut AgentChat, session: &mut solidcraft_engine::Session) -> Option<u64> {
    let call = chat.backend.as_ref()?.tool_call()?;
    let c = chat.turn.as_mut()?.call.as_mut().filter(|c| c.is_in(session) && session.checkpoints().any(|id| id == c.checkpoint))?;
    let now = Seen::of(session);
    c.changed_meanwhile |= now != c.seen;
    c.seen = now;
    Some(call)
}

/// After it ran: each request of the call that changed the design is a step. The call is over once
/// its checkpoint is used up. A request that showed another tab leaves another design here, whose
/// checkpoints say nothing about the call.
fn after_step(chat: &mut AgentChat, session: &mut solidcraft_engine::Session, before: Option<u64>) {
    let Some(call) = before else { return };
    let Some(turn) = chat.turn.as_mut() else { return };
    let Some(c) = turn.call.as_mut().filter(|c| c.is_in(session)) else { return };
    let now = Seen::of(session);
    if !session.checkpoints().any(|id| id == c.checkpoint) {
        // Gone back to, not forgotten: the design changed with it. Forgotten after a refusal, the
        // steps stay, which nothing would say later.
        let (steps, back, kept) = (c.steps, c.seen != now, c.seen == now && c.refused);
        match c.outer.take().filter(|outer| session.checkpoints().any(|id| id == *outer)) {
            Some(outer) => {
                c.checkpoint = outer;
                c.seen = now;
                if back || kept {
                    c.steps = 0;
                }
            }
            None => turn.call = None,
        }
        if (chat.stopped || chat.steering) && steps > 0 && (back || kept) {
            let text = if kept { tr!("ui.agent_chat_stopped_kept_changed").to_string() } else { undone_text(steps) };
            chat.notice(text, false);
        }
    } else if c.call == call && c.seen != now {
        c.steps += 1;
        c.seen = now;
    }
}

fn undone_text(steps: usize) -> String {
    if steps == 1 { tr!("ui.agent_chat_stopped_undone_one").to_string() } else { tr!("ui.agent_chat_stopped_undone", n = &steps.to_string()) }
}

/// The script or batch `chat` is in the middle of, with its message.
fn running_call(chat: &AgentChat) -> Option<(Undoable, Arc<std::sync::atomic::AtomicBool>)> {
    let (turn, backend) = (chat.turn.as_ref()?, chat.backend.as_ref()?);
    let call = turn.call.clone().filter(|c| backend.tool_call() == Some(c.call) || backend.call_left_behind(c.call))?;
    Some((call, Arc::clone(&turn.active)))
}

/// New chat stops a script or batch halfway: take its steps back here and now, as nothing answers
/// the call's own request to go back once its conversation is gone (#39667). Not when anyone else
/// changed the design since: then the steps stay. The parameters to go back with.
fn take_back(session: &mut solidcraft_engine::Session, call: &mut Undoable) -> Option<Value> {
    call.changed_meanwhile |= Seen::of(session) != call.seen;
    (call.steps > 0 && !call.changed_meanwhile).then(|| json!({"checkpoint": call.checkpoint}))
}

/// After [`take_back`]: nobody goes back to the call's checkpoints any more, a late request of its
/// own included. What the new conversation says.
fn taken_back(session: &mut solidcraft_engine::Session, call: &Undoable, undone: bool) -> Option<String> {
    for id in std::iter::once(call.checkpoint).chain(call.outer) {
        session.drop_checkpoint(id);
    }
    (call.steps > 0).then(|| {
        if undone {
            undone_text(call.steps)
        } else if call.changed_meanwhile {
            tr!("ui.agent_chat_stopped_kept_changed").to_string()
        } else {
            tr!("ui.agent_chat_stopped_kept").to_string()
        }
    })
}

/// [`take_back`] for the conversation shown, in the design its script works on: that may be
/// another tab's.
fn take_back_running_call(app: &mut SolveApp) -> Option<String> {
    let (mut call, active) = running_call(&app.agent_chat)?;
    if call.is_in(&app.session) {
        let undone = take_back(&mut app.session, &mut call)
            .is_some_and(|params| with_tool_request(app, Some(&active), |app| app.run("edit.restore_checkpoint", params)).is_ok());
        return taken_back(&mut app.session, &call, undone);
    }
    let slot = app.docs.background_mut().find(|slot| call.is_in(&slot.session))?;
    let (text, form_restored) = take_back_running_call_on(&mut app.agent_chat, &mut slot.session);
    if form_restored {
        slot.clear_forms();
    }
    text
}

/// [`take_back_running_call`] on a design that isn't shown; also whether its Form was put back.
fn take_back_running_call_on(chat: &mut AgentChat, session: &mut solidcraft_engine::Session) -> (Option<String>, bool) {
    let Some((mut call, active)) = running_call(chat).filter(|(call, _)| call.is_in(session)) else { return (None, false) };
    let back = take_back(session, &mut call)
        .and_then(|params| with_tool_request_on(chat, session, Some(&active), |session| session.execute("edit.restore_checkpoint", &params)).ok());
    let form_restored = back.as_ref().is_some_and(|reply| reply["form_restored"] == true);
    (taken_back(session, &call, back.is_some()), form_restored)
}

/// Keep the picks made when the user sent the message, even if the transcript
/// is cleared. Their current positions may change during startup or sign-in.
#[derive(Clone, Debug, PartialEq)]
struct Prompt {
    words: String,
    context: Context,
}

impl From<String> for Prompt {
    fn from(words: String) -> Self {
        Self { words, context: Context::default() }
    }
}

impl From<&str> for Prompt {
    fn from(words: &str) -> Self {
        words.to_owned().into()
    }
}

/// A message on its way to the agent: the prompt with quotes written out,
/// whether the view goes with it, its place in the conversation, its files, and what the
/// user asked as typed, for the design's notes (#33142). The request travels with the message, so a
/// note never reads it back from a conversation item that may have gone or been replaced.
type Outgoing = (Prompt, bool, Option<usize>, Vec<attach::Attachment>, String);

/// A message typed while the agent works: shown in the transcript as "Queued" until it is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub text: String,
    pub image: bool,
    pub context: Context,
    /// The files attached to it (they go with it).
    pub files: Vec<attach::Attachment>,
    /// Quoted passages from Assistant replies referenced by quote pills in `text`.
    pub quotes: Vec<QuotePill>,
    /// What the user asked, for the design's notes, when `text` is already the prompt sent to the
    /// agent (a message moved here from the startup queue); `None`: `text` itself, without its quote
    /// pills ([`typed_request`]).
    pub request: Option<String>,
    /// True when queued via the control bridge (`assistant.send`), not typed in the window.
    pub from_control: bool,
    /// Tab id targeted by `assistant.send` when queued, so closed-tab control messages are dropped
    /// instead of running on another design.
    pub control_tab: Option<u64>,
}

impl Pending {
    /// After its text was edited: the marks that still stand for a group are numbered 1, 2, 3 again,
    /// a mark of no group is plain text, and the picks of a mark that was taken out are dropped, as
    /// in the message box. Quote pills follow the same rule.
    fn regroup(&mut self) {
        let (text, order) = pills::renumber(&self.text, &self.context.groups);
        self.text = text;
        self.context = std::mem::take(&mut self.context).regrouped(&order);
        let old_quotes = std::mem::take(&mut self.quotes);
        let known: Vec<(u32, String)> = old_quotes.iter().map(|q| (q.id, q.label.clone())).collect();
        let (text, quote_order) = pills::renumber_quotes(&self.text, &known);
        self.text = text;
        self.quotes = quote_order
            .into_iter()
            .enumerate()
            .filter_map(|(n, old)| {
                old_quotes.iter().find(|q| q.id == old).map(|q| QuotePill {
                    id: u32::try_from(n + 1).unwrap_or(u32::MAX),
                    label: q.label.clone(),
                    full_text: q.full_text.clone(),
                })
            })
            .collect();
    }
}

/// A request held for Allow or Deny.
struct Held {
    id: u64,
    req: ControlRequest,
    since: f64,
    review: Option<hole_review::Review>,
}

/// Starts the chat's own control endpoint for the agent's MCP server (the desktop host provides
/// it): requests arriving there go to the sender; the port it listens on.
pub type ControlStarter = Box<dyn FnMut(Sender<ControlRequest>) -> Option<u16>>;

/// A file not yet on the next message: a picture being read off the window thread (so a large one
/// doesn't stop the window), or a CAD file being imported into the design. Its chip shows
/// meanwhile; it keeps the id it was given when attached, so the files stay in the order they
/// were attached in.
pub(crate) struct Loading {
    pub id: u64,
    pub name: String,
    what: Reading,
}

enum Reading {
    /// A picture decoding, or a pasted one encoding: the file, or why not.
    File(Receiver<std::result::Result<attach::Attachment, String>>),
    /// A CAD file's import into the design: its answer, as a control reply.
    Import(Receiver<crate::control::ControlResponse>),
}

impl Loading {
    /// A CAD file being imported (its part lands in the design whatever the message does).
    pub fn importing(&self) -> bool {
        matches!(self.what, Reading::Import(_))
    }
}

/// The model before an ACP agent was sent another, for when it refuses that one.
struct ModelRevert {
    model: String,
    /// The one sent was not listed, so it leaves the list again.
    unlisted: bool,
    /// The model remembered for this agent.
    saved: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
struct ServiceTierChoice {
    agent_id: String,
    endpoint: String,
    tier: agents::ServiceTier,
}

/// A switch that starts on (`#[derive(Default)]` would start it off). Read and set it through `*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnByDefault(pub bool);

impl Default for OnByDefault {
    fn default() -> Self {
        Self(true)
    }
}

impl std::ops::Deref for OnByDefault {
    type Target = bool;
    fn deref(&self) -> &bool {
        &self.0
    }
}

impl std::ops::DerefMut for OnByDefault {
    fn deref_mut(&mut self) -> &mut bool {
        &mut self.0
    }
}

/// The agent's mode in which it only plans (Claude Code's, and OpenCode's): nothing in the design
/// changes while it is in it (#19571).
const PLAN_MODE: &str = "plan";

/// What the agent is told when a design change is refused in its plan mode.
const PLAN_MODE_REFUSAL: &str =
    "the agent is in plan mode, in which nothing in the design changes: finish the plan and ask the user to approve it (ExitPlanMode)";

/// The user approved the agent's plan with the answer that promises they approve each change
/// (Claude Code's "Yes, manually approve edits", the plan question's one "allow once" answer):
/// every design change then asks first, whatever SolidCraft's permission setting, until the
/// agent's mode moves on from the one that answer put it in (#19571).
#[derive(Debug)]
struct ManualEdits {
    /// The agent's mode when the user answered: its plan mode.
    from: String,
    /// The mode the answer put it in, once seen.
    to: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
static NEXT_CONVERSATION_SCROLL_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
pub struct AgentChat {
    /// The panel is shown (View menu, the application bar's chat button, Ctrl+Shift+A).
    pub open: bool,
    /// Only while dispatching this conversation's own admitted tool request. Window state:
    /// creating/opening a design may carry the conversation, but a person's tab switch may not.
    pub(crate) following_document: bool,
    /// Active tool turn currently dispatching on `SolveApp`, including when the turn belongs to a
    /// parked background conversation rather than the visible tab's `AgentChat`.
    pub(crate) active_tool_turn: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub items: Vec<Item>,
    /// Transcript items evicted from the front of [`Self::items`] when it passed [`MAX_ITEMS`], so
    /// external cursors (`assistant.read` / `assistant.wait`) keep monotonic indices and detect
    /// dropped items.
    pub(crate) evicted_items: u64,
    /// When each item came in, beside it (`times[n]` is `items[n]`'s); shorter when items were
    /// added without one, which then show no time.
    pub(crate) times: Vec<times::Stamp>,
    pub input: String,
    /// The viewer, open on one message's pictures.
    gallery: Option<Gallery>,
    state: Option<State>,
    agent: String,
    images: bool,
    /// The agent takes documents (PDFs) in a message.
    documents: bool,
    /// Send a picture of the view with the next message.
    pub attach_view: bool,
    /// Send what is selected in the model with the next message. On unless turned off.
    pub attach_selection: OnByDefault,
    /// How many things the current selection is by clicks, kept while the selection and the design
    /// stay as they are: (the selection, the design's session and address, the count).
    selected_count: Option<(Vec<solidcraft_engine::Sel>, (u64, usize), usize)>,
    /// What the chip under the pointer stands for, lit up in the model while the pointer is on it.
    pub hover: Vec<solidcraft_engine::Sel>,
    /// The completion card whose changes are shown, and the design revision at the click.
    model_changes_shown: Option<(usize, solidcraft_engine::plugin::DesignToken)>,
    /// The pill or chip the pointer is on, as the panel saw it while drawing; the host lights what
    /// it stands for after the draw ([`light_hovered`]).
    pub hovered: Option<panel::Hovered>,
    /// Viewport hover preview contributed by hovering an entity link in the assistant transcript.
    pub(crate) link_hover: entity_links::LinkViewportHover,
    /// Cached index of linkable entities in the active design and open tabs.
    entity_index_cache: entity_links::EntityIndexCache,
    /// Per-block layout heights, off-screen focus/selection tracking, and scroll targets (#chatscroll).
    #[cfg(not(target_arch = "wasm32"))]
    transcript_cache: panel::TranscriptLayoutCache,
    /// What was lit last, and for which entries in which design (a hash): the pointer resting on a
    /// pill asks every frame.
    lit_cache: Option<(u64, Vec<solidcraft_engine::Sel>)>,
    pub gone: Gone,
    /// Counts up whenever chips are added, removed or the conversation shifts: the flags in
    /// [`Gone`] are worked out again.
    chips_version: u64,
    /// What the user picked with Pick context (or `@`) for the next message: one pill per pick, each
    /// marked in the text where it was made.
    pub pills: Vec<Pill>,
    /// The number the next pill gets.
    next_pill: u32,
    /// Quoted excerpts from Assistant replies for the next message, each marked in `input`.
    pub quotes: Vec<QuotePill>,
    /// The number the next quote pill gets.
    next_quote: u32,
    /// Transient UI state for the floating Quote button over selected Assistant reply text.
    #[cfg(not(target_arch = "wasm32"))]
    quote_anchor: panel::QuoteAnchor,
    /// Where in the box (character) the pick being made goes; the end when unknown.
    pick_at: Option<usize>,
    /// Put the caret here (character) in the box on the next frame.
    caret_to: Option<usize>,
    /// How long the box was last frame (characters): an `@` typed since is a single new character.
    input_chars: usize,
    auth: Vec<acp::AuthMethod>,
    auth_status: Option<String>,
    /// A message typed before the agent was ready: its prompt, whether the view goes with it, its
    /// place in the conversation, its files and the request as typed ([`Outgoing`]).
    queued: Option<Outgoing>,
    /// Whether [`Self::queued`] came from the control bridge (`assistant.send`).
    queued_from_control: bool,
    /// Tab id targeted by [`Self::queued`] when it came from `assistant.send`.
    queued_control_tab: Option<u64>,
    /// Messages typed while the agent works, in order. They go as one prompt when the turn ends
    /// (or at once with Send now); after Stop they wait for Send.
    pub pending: Vec<Pending>,
    /// The queued message being edited, and its text so far.
    pub pending_edit: Option<(usize, String)>,
    /// Send now was pressed: the queue goes as soon as the cancelled turn has ended.
    steering: bool,
    /// The turn was stopped: its queue is not sent by itself.
    stopped: bool,
    /// Why the last turn ended.
    ended: Option<String>,
    /// New chat while a message ran: its late end is not reported.
    discard_end: bool,
    /// A turn ended normally and nobody has looked since: the tab's Done mark ([`tab_status`]). Cleared
    /// by showing the tab, opening the panel on it, a new turn, New chat and disconnecting.
    pub(crate) unread_done: bool,
    /// The mode to put back when the fresh session is ready.
    restore_mode: Option<String>,
    /// The user approved the agent's plan with "manually approve edits" ([`ManualEdits`]).
    manual_edits: Option<ManualEdits>,
    /// The user approved the agent's plan, so its plan mode has ended even before the agent
    /// reports its next mode.
    plan_approved: bool,
    /// New chat is waiting for the user's yes (a message is running or queued).
    pub confirm_new: bool,
    /// The export dialog is open, with this choice for including tool details.
    #[cfg(not(target_arch = "wasm32"))]
    export_tools: Option<bool>,
    /// What the panel recorded this frame, run after it is drawn (`panel::run`).
    pub actions: Vec<panel::PanelAction>,
    /// What the panel measured for the shared panel host this frame, handed over after it is drawn.
    pub report: panel::ContentReport,
    /// Where the panel was drawn last (for its shortcuts).
    pub panel_rect: Option<egui::Rect>,
    /// A pointer press in the transcript owns keys just like a focused text editor.
    keyboard_owned: bool,
    /// Select All (Ctrl+A) in the transcript took the whole conversation (#10676).
    all_selected: bool,
    /// The last message sent, kept to send again after a sign-in (its files too).
    last: Option<Outgoing>,
    /// The task of a turn the agent could not finish (the provider's usage limit, or any other
    /// error): it waits to be continued, with its files, when the agent can work again (#16318).
    unfinished: Option<Outgoing>,
    /// Files for the next message (pictures, text files, imported parts), shown as chips.
    pub(crate) attachments: Vec<attach::Attachment>,
    /// Pictures pasted so far, to name the next one.
    pasted: usize,
    /// When the last text paste arrived (input time), so the V key coming up after it isn't a second paste.
    pub(crate) text_pasted_at: Option<f64>,
    /// The chips' thumbnails, by the picture they show.
    thumbs: std::collections::HashMap<u64, egui::TextureHandle>,
    /// The last id given to a file added to a message.
    last_file_id: u64,
    /// Files and folders sent by path in this conversation, as their real paths: the agent's own
    /// read tools may read inside them without asking the user (see [`on_permission`]).
    by_path: Vec<std::path::PathBuf>,
    /// Claude Code's plan folder for the running agent ([`acp::PLANS_FOLDER`] in its working
    /// folder): its writes there are allowed (see [`on_permission`]). `None` before it starts.
    plans: Option<std::path::PathBuf>,
    /// Where Claude Code keeps the sessions it runs in its working folder
    /// ([`acp::claude_project_dir`]): its reads of its own saved tool results there are allowed
    /// (see [`on_permission`]). `None` before it starts.
    results: Option<std::path::PathBuf>,
    /// Files still being read for the next message.
    pub(crate) loading: Vec<Loading>,
    /// Where the chat was drawn last frame (the panel, or its folded strip), for drops; `None`
    /// when it isn't drawn.
    pub(crate) drop_rect: Option<egui::Rect>,
    /// The command the running agent was started with.
    argv: Vec<String>,
    /// The agent picked for this conversation (the header's switcher); `None`: the default.
    pub agent_id: Option<String>,
    /// The agent the running backend is (for permissions and "always allow").
    running_id: String,
    /// The popped-out chat window was given its saved place (it is open); see `panel::window_builder`.
    pub(crate) window_placed: bool,
    /// The agent's own modes, and the current one.
    modes: Vec<(String, String)>,
    mode: String,
    /// The models the agent offers (none: no picker), and the current one.
    pub models: Vec<acp::ModelInfo>,
    pub model: String,
    /// The provider picked in the header when the models come from several providers (`None`: the
    /// current model's). It only narrows the model list; the agent keeps its model until one is chosen.
    pub model_provider: Option<String>,
    /// Why the running endpoint's models could not be listed, for the picker.
    pub models_note: Option<String>,
    /// What to put back if the running ACP agent refuses the model it was last sent.
    model_revert: Option<ModelRevert>,
    /// The typed model an agent's model option was sent, until it answers.
    typed_model: Option<String>,
    pub config_options: Option<Vec<acp::ConfigOption>>,
    pub config_pending: bool,
    /// Config `(option_id, value)` pairs already sent from saved Preferences for the active session.
    applied_saved_configs: std::collections::BTreeSet<(String, String)>,
    /// An endpoint's tier override for this conversation.
    #[cfg(not(target_arch = "wasm32"))]
    api_service_tier: Option<ServiceTierChoice>,
    /// An API endpoint's models, kept per endpoint (its base URL) for the next connection.
    models_cache: std::collections::HashMap<String, Vec<acp::ModelInfo>>,
    /// The running API agent's endpoint (empty for other agents).
    running_endpoint: String,
    /// What kind of agent the running backend is (`None`: not known, judged as an endpoint).
    running_kind: Option<agents::Kind>,
    pub(crate) backend: Option<Box<dyn ChatBackend>>,
    /// The last custom instructions text pushed to `backend` for this chat (#30782).
    pub(crate) synced_instructions: Option<String>,
    turn: Option<Turn>,
    /// The design as the agent last saw it: at the end of its last turn that it answered or worked
    /// in. The next message tells it when the design is no longer that one (#10854).
    seen: Option<Revision>,
    /// Which design (`session.uid`, name, optional path) the agent last saw, so switching tabs
    /// with a shared conversation informs the agent on its next turn (#16282).
    seen_design: Option<Box<(u64, String, Option<String>)>>,
    tools_available: Option<bool>,
    /// The agent was started with SolidCraft's tools (solidcraft-cli and the control port were
    /// both there): if they are still unavailable, they failed to start, not to be found.
    tools_bridged: bool,
    /// The latest completed turn's notice; older notices remain in the transcript.
    turn_warning: Option<String>,
    /// Latest token / context-window usage reported by the backend (`None` until reported).
    pub usage: Option<backend::Usage>,
    held: Vec<Held>,
    next_approval: u64,
    /// The chat's control endpoint: the port, and its requests.
    pub tools_port: Option<u16>,
    tools_rx: Option<Receiver<ControlRequest>>,
    /// The calls given up on that had not gone back when their message ended: refused if their
    /// tools ask for that later ([`backend::ChatBackend::call_left_behind`]).
    left_behind: Vec<Undoable>,
    tools_tx: Option<Sender<ControlRequest>>,
    /// Settings → AI: the Add agent dialog and connection tests.
    pub settings: settings::State,
    /// Latest authentication evidence from a connection test or a chat, per agent; never saved.
    /// It belongs to the window, not to one tab's conversation.
    login_results: std::collections::HashMap<String, bool>,
    /// Desktop host hook: start the endpoint on demand.
    pub control_starter: Option<ControlStarter>,
    /// The picker is unfolded (it folds to one line once an agent is connected).
    picking: Option<bool>,
    /// This launch connects the agent started last once the installed agents are known ([`begin`]).
    connect_at_start: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) detection: Option<discover::Detection>,
    #[cfg(not(target_arch = "wasm32"))]
    detecting: Option<Receiver<discover::Detection>>,
    #[cfg(not(target_arch = "wasm32"))]
    pending_model_probes: Vec<agents::Entry>,
    #[cfg(not(target_arch = "wasm32"))]
    active_model_probe: Option<ModelProbe>,
    /// Optional persistence root override (tests set a temp folder; production uses `store::default_root()`).
    /// Window state, not per-tab.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) store_root: Option<std::path::PathBuf>,
    /// Stable identifier for the active conversation in the persistent store.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) conv_id: String,
    /// Ownership stamp of the `active/` folder on disk this conversation last loaded or saved.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) disk_stamp: Option<store::ActiveStamp>,
    /// When this conversation started (ms since epoch).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) conv_created_at: u64,
    /// Conversation state changed since the last write to disk.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) persist_dirty: bool,
    /// Last wall-clock time (`crate::now_ms`) this conversation attempted a save to disk.
    #[cfg(not(target_arch = "wasm32"))]
    last_persisted_at: Option<f64>,
    /// Consecutive failed persistence attempts; backs off debounced retries instead of retrying every frame.
    #[cfg(not(target_arch = "wasm32"))]
    persist_failures: u32,
    /// Last persisted draft fingerprint so typing in the input box schedules a debounced save.
    #[cfg(not(target_arch = "wasm32"))]
    persisted_draft_hash: u64,
    /// Chat history dialog state (previous archived chats for the active design).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) history_open: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) history_entries: Vec<store::ArchiveSummary>,
    /// This conversation was restored from disk and has not yet been reconnected to a live backend.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) restored_from_store: bool,
    /// Persisted ACP session id (populated and resumed in PR 2).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved_session_id: Option<String>,
    /// Agent id that owns `saved_session_id`, stored separately from `agent_id` so switching
    /// agents before saving never pairs a foreign `session_id` with the newly chosen agent.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved_session_agent_id: Option<String>,
    /// Working folder the persisted ACP session was created in.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved_session_cwd: Option<String>,
    /// API endpoint base URL that last sent/saved this conversation (used to warn before sharing a
    /// restored conversation with a different or edited API endpoint).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved_agent_base_url: Option<String>,
    /// Lightweight design fingerprint saved with the last turn (used in PR 2 stale-CAD guard).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved_fingerprint: Option<String>,
    /// Last persisted ACP config choices kept when a restored chat is saved before reconnecting.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) saved_config_choices: std::collections::BTreeMap<String, String>,
    /// True once this conversation has been loaded from or written to disk, distinguishing an
    /// untouched blank tab from one whose draft was explicitly cleared by the user.
    #[cfg(not(target_arch = "wasm32"))]
    has_saved_on_disk: bool,
    /// Stable unsaved-chat identifier used when an unsaved design has no recovery autosaver yet
    /// (e.g. chatting before making a CAD edit, after clean-design undo cleanup, or with autosave
    /// disabled). Kept in sync with any active autosaver id and migrated automatically on save.
    #[cfg(not(target_arch = "wasm32"))]
    fallback_unsaved_id: Option<String>,
    /// Archive id awaiting confirmation inside the Chat history dialog before discarding unsent
    /// draft-only work or pending attachments.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) history_confirm_open: Option<String>,
    /// True while an unsaved tab is closing and about to be discarded, suppressing the outgoing
    /// tab-switch flush so its unsaved directory is never recreated right before deletion.
    #[cfg(not(target_arch = "wasm32"))]
    discarding_for_close: bool,
    /// Native session resume was unavailable or the agent changed: seed the next prompt with the
    /// saved plan and recent transcript as hidden context.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) pending_resume_seed: bool,
    /// On the first turn after restoring from disk, compare the current design against
    /// `saved_fingerprint` and inject a stale-CAD note only if the design changed.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) check_stale_design: bool,
    /// Defer seeding/notice until the replacement ACP session reaches `Event::Ready` so a startup
    /// failure preserves `restored_from_store` for the next retry.
    #[cfg(not(target_arch = "wasm32"))]
    pending_fallback_on_ready: bool,
    /// True from restoring a non-empty conversation until its first live turn is actually sent, so
    /// API endpoint mismatch notices remain visible before sending even after `Event::Ready` and
    /// switching endpoints before sending keeps reloading the saved transcript.
    #[cfg(not(target_arch = "wasm32"))]
    awaiting_first_resumed_turn: bool,
    /// API service name to warn about on `Event::Ready` when resuming a saved chat on a different
    /// or edited API endpoint.
    #[cfg(not(target_arch = "wasm32"))]
    pending_api_endpoint_notice: Option<String>,
    /// Stable per-conversation scroll owner and last `ScrollArea` state, carried with `AgentChat`
    /// across tab swaps so switching design tabs never resets or rewinds scroll (#28309).
    #[cfg(not(target_arch = "wasm32"))]
    conversation_scroll_id: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) scroll_state: Option<egui::scroll_area::State>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) last_scroll_area_id: Option<egui::Id>,
}

#[cfg(not(target_arch = "wasm32"))]
struct ModelProbe {
    agent_id: String,
    is_acp: bool,
    backend: Box<dyn ChatBackend>,
    started: std::time::Instant,
    models_cached_at: Option<std::time::Instant>,
    configs_cached: bool,
}

impl Drop for AgentChat {
    fn drop(&mut self) {
        self.clear_model_probes(true);
        self.stop_backend(true);
    }
}

/// What the chat panel asks of the conversation while drawing, from the chat's own state.
impl AgentChat {
    /// Stable per-conversation identity for syncing `ScrollArea` state across tab hosts (#28309).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn ensure_conversation_scroll_id(&mut self) -> u64 {
        if self.conversation_scroll_id == 0 {
            self.conversation_scroll_id = NEXT_CONVERSATION_SCROLL_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.conversation_scroll_id
    }

    /// Forget saved transcript scroll state when starting a fresh conversation (#28309).
    pub(crate) fn reset_scroll(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.conversation_scroll_id = 0;
            self.scroll_state = None;
            self.last_scroll_area_id = None;
        }
    }

    /// New chat would lose something: a turn running, queued messages or attached files.
    pub fn new_chat_needs_confirm(&self) -> bool {
        self.state() == State::Busy || !self.pending.is_empty() || self.files() > 0
    }

    /// Opening an archived chat from Chat history would discard unsent work that will not be
    /// preserved in an archive: composer or queued file attachments, or a draft/queue with no transcript.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn has_unarchived_unsent_work(&self) -> bool {
        let has_draft = !self.input.trim().is_empty() || !self.pending.is_empty() || !self.quotes.is_empty();
        self.files() > 0 || self.pending.iter().any(|p| !p.files.is_empty()) || (self.items.is_empty() && has_draft)
    }

    /// The agent reports models and is running.
    pub fn models_shown(&self) -> bool {
        !self.models.is_empty() && self.state().running()
    }

    /// The providers the models come from, with how many each, when there are two or more.
    pub fn model_providers(&self) -> Vec<(String, usize)> {
        self.model_providers_filtered(&[])
    }

    /// [`AgentChat::model_providers`] restricted to `allowed` when non-empty.
    pub fn model_providers_filtered(&self, allowed: &[String]) -> Vec<(String, usize)> {
        let models = filter_visible_models(&self.models, allowed, self.custom_models_accepted());
        providers_of(&models)
    }

    /// The provider whose models the picker opens on: the chosen one, else the current model's, else the first.
    pub fn shown_provider(&self) -> Option<String> {
        self.shown_provider_filtered(&[])
    }

    /// [`AgentChat::shown_provider`] restricted to `allowed` when non-empty.
    pub fn shown_provider_filtered(&self, allowed: &[String]) -> Option<String> {
        let models = filter_visible_models(&self.models, allowed, self.custom_models_accepted());
        let providers = providers_of(&models);
        if let Some(p) = &self.model_provider
            && providers.iter().any(|(n, _)| n == p)
        {
            return Some(p.clone());
        }
        let current = models.iter().find(|m| m.id == self.model).map(provider_of);
        current.filter(|p| providers.iter().any(|(n, _)| n == p)).or_else(|| providers.first().map(|(n, _)| n.clone()))
    }

    /// Every model with its label, provider group and tip, as the picker lists them.
    pub fn grouped_models(&self) -> Vec<(acp::ModelInfo, String, Option<String>, String)> {
        self.grouped_models_filtered(&[])
    }

    /// [`AgentChat::grouped_models`] restricted to `allowed` when non-empty.
    pub fn grouped_models_filtered(&self, allowed: &[String]) -> Vec<(acp::ModelInfo, String, Option<String>, String)> {
        let models = filter_visible_models(&self.models, allowed, self.custom_models_accepted());
        let rows = model_rows(&models);
        models.into_iter().zip(rows).map(|(m, (label, group, tip))| (m, label, group, tip)).collect()
    }

    /// The running agent takes a model typed in rather than picked from its list.
    pub fn custom_models_accepted(&self) -> bool {
        if self.backend.is_none() || !self.state().running() {
            return false;
        }
        match self.config_options.as_ref() {
            Some(options) => options.iter().any(is_model_option),
            None => !self.running_endpoint.is_empty() || !self.models.is_empty(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn service_tier(&self, entry: &agents::Entry) -> agents::ServiceTier {
        self.api_service_tier
            .as_ref()
            .filter(|choice| choice.agent_id == entry.id && choice.endpoint == entry.base_url && entry.service_tiers().contains(&choice.tier))
            .map_or(agents::ServiceTier::Default, |choice| choice.tier)
    }
}

impl AgentChat {
    /// The active turn's validity flag, for async requests started synchronously during a turn
    /// (Part of #23624).
    pub(crate) fn active_turn(&self) -> Option<Arc<std::sync::atomic::AtomicBool>> {
        self.turn.as_ref().map(|t| Arc::clone(&t.active))
    }

    pub(crate) fn has_active_turn(&self) -> bool {
        self.turn.is_some()
    }

    pub(crate) fn has_queued(&self) -> bool {
        self.queued.is_some()
    }

    pub(crate) fn has_held(&self) -> bool {
        !self.held.is_empty()
    }

    pub(crate) fn target_tab(&self) -> Option<u64> {
        self.turn.as_ref().and_then(|t| t.target_tab)
    }

    pub(crate) fn is_busy_on_tab(&self, tab: u64) -> bool {
        tab != 0 && self.target_tab() == Some(tab)
    }

    /// Exchange document state, keeping window services and preferences UI in the window.
    pub(crate) fn swap_document(&mut self, other: &mut Self) {
        std::mem::swap(self, other);
        std::mem::swap(&mut self.open, &mut other.open);
        std::mem::swap(&mut self.following_document, &mut other.following_document);
        std::mem::swap(&mut self.active_tool_turn, &mut other.active_tool_turn);
        std::mem::swap(&mut self.settings, &mut other.settings);
        std::mem::swap(&mut self.control_starter, &mut other.control_starter);
        std::mem::swap(&mut self.models_cache, &mut other.models_cache);
        std::mem::swap(&mut self.window_placed, &mut other.window_placed);
        std::mem::swap(&mut self.connect_at_start, &mut other.connect_at_start);
        // A sign-in proven in one tab holds for that agent in every tab (#9293).
        std::mem::swap(&mut self.login_results, &mut other.login_results);
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::mem::swap(&mut self.detection, &mut other.detection);
            std::mem::swap(&mut self.detecting, &mut other.detecting);
            std::mem::swap(&mut self.pending_model_probes, &mut other.pending_model_probes);
            std::mem::swap(&mut self.active_model_probe, &mut other.active_model_probe);
            std::mem::swap(&mut self.store_root, &mut other.store_root);
        }
        // Hit regions must be measured again for the incoming conversation.
        self.panel_rect = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.quote_anchor.clear();
            other.quote_anchor.clear();
        }
        self.keyboard_owned = false;
        self.all_selected = false;
        self.drop_rect = None;
        self.model_changes_shown = None;
        other.model_changes_shown = None;
    }

    pub(crate) fn disconnect_document(&mut self, session: &mut solidcraft_engine::Session, wait: bool) {
        finish_turn(self, session);
        self.unread_done = false;
        self.clear_config();
        self.usage = None;
        self.stop_backend(wait);
        if self.state.is_some() {
            self.state = Some(State::Off);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn disconnect_document_async(&mut self, session: &mut solidcraft_engine::Session) -> Option<std::thread::JoinHandle<()>> {
        finish_turn(self, session);
        self.clear_config();
        self.usage = None;
        let handle = self.stop_backend_async();
        if self.state.is_some() {
            self.state = Some(State::Off);
        }
        handle
    }

    pub(crate) fn clear_model_changes(&mut self) {
        self.model_changes_shown = None;
    }

    pub(crate) fn disconnect_endpoint(&mut self, session: &mut solidcraft_engine::Session, id: &str) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        settings::forget_card_listing(&mut self.settings, id);
        if self.running_id == id {
            self.disconnect_document(session, false);
            true
        } else {
            false
        }
    }

    fn clear_model_probes(&mut self, wait: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.pending_model_probes.clear();
            if let Some(mut probe) = self.active_model_probe.take() {
                probe.backend.cancel();
                probe.backend.shutdown(wait);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = wait;
    }

    fn clear_config(&mut self) {
        if self.config_options.take().is_some() {
            self.models.clear();
            self.model.clear();
            self.modes.clear();
            self.mode.clear();
            self.model_provider = None;
        }
        self.config_pending = false;
        self.typed_model = None;
        self.applied_saved_configs.clear();
    }

    fn apply_config_snapshot(&mut self, options: Vec<acp::ConfigOption>) {
        self.config_options = Some(options.clone());
        let model = options.iter().find(|o| is_model_option(o));
        self.models = model
            .map(|o| {
                o.options.iter().map(|x| acp::ModelInfo { id: x.value.clone(), name: x.name.clone(), description: x.description.clone() }).collect()
            })
            .unwrap_or_default();
        let current = model.map_or_else(String::new, |o| o.current_value.clone());
        if current != self.model {
            self.model_provider = None;
        }
        self.model = current;
        let mode = options.iter().find(|o| o.category == "mode");
        self.modes = mode.map(|o| o.options.iter().map(|x| (x.value.clone(), x.name.clone())).collect()).unwrap_or_default();
        self.mode = mode.map_or_else(String::new, |o| o.current_value.clone());
        self.mode_reported();
    }
    /// Put a file on the next message with an id of its own; its name back.
    fn add_file(&mut self, file: attach::Attachment) -> String {
        let id = self.next_file_id();
        self.place(id, file)
    }
    fn next_file_id(&mut self) -> u64 {
        self.last_file_id += 1;
        self.last_file_id
    }
    /// A file goes where its id says: the order the files were attached in.
    fn place(&mut self, id: u64, mut file: attach::Attachment) -> String {
        file.id = id;
        let name = file.name.clone();
        let at = self.attachments.partition_point(|f| f.id < id);
        self.attachments.insert(at, file);
        name
    }
    /// The files and folders of a message being sent that go by their path, and that its text
    /// (`sent`) names, join [`Self::by_path`], resolved through links, so a read that leads
    /// elsewhere doesn't match. The most recent [`MAX_BY_PATH`] are kept.
    fn send_by_path(&mut self, files: &[attach::Attachment], sent: &str) {
        for f in files {
            let path = match &f.content {
                attach::Content::Reference { path, .. } | attach::Content::Folder { path } | attach::Content::Pdf { path, .. } => path,
                _ => continue,
            };
            if !sent.contains(&format!("at {})", path.display())) {
                continue;
            }
            if let Ok(real) = std::fs::canonicalize(path)
                && !self.by_path.contains(&real)
            {
                self.by_path.push(real);
            }
        }
        let over = self.by_path.len().saturating_sub(MAX_BY_PATH);
        self.by_path.drain(..over);
    }
    /// The path, resolved through links, lies in a file or folder sent by path in this conversation:
    /// a link inside an attached folder that leads out of it doesn't count.
    pub(crate) fn attached_by_path(&self, path: &std::path::Path) -> bool {
        let Ok(real) = std::fs::canonicalize(path) else { return false };
        self.by_path.iter().any(|sent| real.starts_with(sent))
    }
    /// Files on the next message, read or still being read.
    fn files(&self) -> usize {
        self.attachments.len() + self.loading.len()
    }
    /// Files on the next message whose contents go with it (read or still being read): those that
    /// go by their path don't count.
    fn files_sent(&self) -> usize {
        self.attachments.iter().filter(|f| !f.by_place()).count() + self.loading.len()
    }
    /// Read a file for the next message on a worker thread, in the window's language.
    #[cfg(not(target_arch = "wasm32"))]
    fn load(
        &mut self,
        name: String,
        job: impl FnOnce() -> std::result::Result<attach::Attachment, String> + Send + 'static,
    ) -> std::result::Result<String, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let language = solidcraft_ui_text::language();
        std::thread::Builder::new()
            .name("chat-file".into())
            .spawn(move || {
                let _language = solidcraft_ui_text::scope(language);
                let _ = tx.send(job());
            })
            .map_err(|e| tr!("ui.agent_chat_file_error", name = &name, error = &e.to_string()))?;
        let id = self.next_file_id();
        self.loading.push(Loading { id, name: name.clone(), what: Reading::File(rx) });
        Ok(name)
    }
    /// A CAD file whose import was asked for: it joins the message once the import is in.
    fn importing(&mut self, name: String, rx: Receiver<crate::control::ControlResponse>) -> String {
        let id = self.next_file_id();
        self.loading.push(Loading { id, name: name.clone(), what: Reading::Import(rx) });
        name
    }

    pub fn state(&self) -> State {
        self.state.unwrap_or(State::Off)
    }
    /// The agent is ready but was started without SolidCraft's tools (no `solidcraft-cli` was
    /// found, or no control port), so no reply can read or change the design (#12283).
    pub(crate) fn without_design(&self) -> bool {
        self.state() == State::Ready && self.tools_available == Some(false)
    }
    /// Why [`Self::without_design`], and what to do about it: the chat's endpoint did not start,
    /// `solidcraft-cli` was not found (as the notice `connect` posts says), or it was found but
    /// its tools did not start (an endpoint agent whose MCP start failed; the error is in the chat).
    pub(crate) fn no_design_hint(&self) -> &'static str {
        if self.tools_port.is_none() {
            tr!("ui.agent_chat_no_control")
        } else if self.tools_bridged {
            tr!("ui.agent_chat_tools_not_started")
        } else {
            tr!("ui.agent_chat_no_design_hint")
        }
    }
    #[cfg(test)]
    pub(crate) fn set_state(&mut self, state: State) {
        self.state = Some(state);
    }
    #[cfg(test)]
    pub(crate) fn start_test_turn(&mut self, session: &solidcraft_engine::Session, target_tab: Option<u64>) {
        start_turn_with_on(self, session, target_tab, "task".into(), false, None, Vec::new(), None, None, None);
    }
    #[cfg(test)]
    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped
    }
    fn push(&mut self, item: Item) {
        if self.items.len() >= MAX_ITEMS {
            let drop = MAX_ITEMS / 10;
            self.items.drain(..drop);
            self.evicted_items = self.evicted_items.saturating_add(drop as u64);
            self.chips_version += 1;
            self.times.drain(..self.times.len().min(drop));
        }
        // Items added without a time (none are, outside tests) keep their places unknown.
        self.times.resize(self.items.len(), times::Stamp::default());
        self.items.push(item);
        self.times.push(times::Stamp::now());
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.persist_dirty = true;
        }
    }
    /// Take the item at `at` out of the conversation, with its time.
    fn remove_item(&mut self, at: usize) {
        if at < self.items.len() {
            self.items.remove(at);
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.persist_dirty = true;
                self.transcript_cache.invalidate_from(self.evicted_items + at as u64);
            }
        }
        if at < self.times.len() {
            self.times.remove(at);
        }
    }
    /// When the item at `n` came in (not known: an item added without one).
    pub(crate) fn stamp(&self, n: usize) -> times::Stamp {
        if self.times.len() > self.items.len() { times::Stamp::default() } else { self.times.get(n).copied().unwrap_or_default() }
    }
    /// While the agent works on a message: when it last said or did something.
    pub(crate) fn heard_at(&self) -> Option<f64> {
        self.turn.as_ref().filter(|_| self.state() == State::Busy).map(|t| t.heard)
    }
    fn current_stage(&self) -> Option<&str> {
        self.turn.as_ref().filter(|_| self.state() == State::Busy && !self.stopped && !self.steering).and_then(|turn| turn.current_stage.as_deref())
    }
    /// Keep the picture just sent with the message at `at` in the conversation (the user can open
    /// it). A message sent again (after a sign-in) has its picture already: nothing is added, and
    /// never to another message.
    fn keep_picture(&mut self, at: Option<usize>, png: Vec<u8>) {
        if let Some(Item::User { image: true, pictures, .. }) = at.and_then(|i| self.items.get_mut(i))
            && !pictures.iter().any(|p| p.view)
            && png.len() <= MAX_PICTURE_BYTES
        {
            pictures.push(Picture::shared(Arc::new(png), "", true));
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.persist_dirty = true;
            }
        }
    }
    /// Say that the agent refused a model, and in its words why.
    fn model_refused(&mut self, model: &str, error: &str) {
        let text = tr!("ui.agent_chat_model_rejected", model = model, error = error);
        self.notice(text.chars().take(MODELS_NOTE_CAP).collect::<String>(), true);
    }
    fn notice(&mut self, text: impl Into<String>, error: bool) {
        self.push(Item::Notice { text: text.into(), error });
    }
    /// Keep one notice per refusal in a turn, even with other calls between repeats.
    fn gate_refused(&mut self, reason: &str) {
        let text = tr!("ui.agent_chat_refused", reason = reason).to_string();
        let Some(turn) = self.turn.as_mut() else {
            self.notice(text, false);
            return;
        };
        let count = turn.refusals.entry(text.clone()).or_default();
        let previous =
            if *count > 1 { tr!("ui.agent_chat_refused_repeat", message = &text, count = &count.to_string()).to_string() } else { text.clone() };
        *count = count.saturating_add(1);
        let repeated = tr!("ui.agent_chat_refused_repeat", message = &text, count = &count.to_string()).to_string();
        if *count > 1
            && let Some(Item::Notice { text, .. }) =
                self.items.iter_mut().rev().find(|item| matches!(item, Item::Notice { text, error: false, .. } if text == &previous))
        {
            *text = repeated;
            return;
        }
        let shown = if *count > 1 { repeated } else { text };
        self.notice(shown, false);
    }

    /// Whether a card in the conversation waits for the person's answer (an approval or a
    /// permission not answered yet): the card the panel keeps in view above the message box.
    pub fn awaits_answer(&self) -> bool {
        self.items.iter().any(|item| matches!(item, Item::Approval { answer: None, .. } | Item::Permission { answer: None, .. }))
    }

    /// Requests waiting for Allow or Deny.
    pub fn waiting(&self) -> usize {
        self.held.len() + self.items.iter().filter(|i| matches!(i, Item::Permission { answer: None, .. })).count()
    }

    /// `backend` is the chat's from now on. It counts its calls from 1 again, and those of the one
    /// before are gone with its tools.
    fn take_on(&mut self, backend: Box<dyn ChatBackend>) {
        self.backend = Some(backend);
        self.left_behind.clear();
    }

    /// Remember a call that is no longer the message's when its tools may still ask to go back.
    fn leave_behind(&mut self, c: Undoable) {
        if self.backend.as_ref().is_some_and(|b| b.call_left_behind(c.call)) {
            self.left_behind.push(c);
        }
    }

    fn prepare_stop_backend(&mut self) -> Option<Box<dyn ChatBackend>> {
        if let Some(turn) = &self.turn {
            turn.active.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        self.steering = false;
        // A discarded backend can no longer finish the retired turn.
        self.discard_end = false;
        // The next agent starts without this one's memory of the design.
        self.seen = None;
        self.seen_design = None;
        let mut backend = self.backend.take();
        if let Some(b) = backend.as_mut() {
            b.cancel();
        }
        for h in self.held.drain(..) {
            let _ = h.req.reply.send(json!({"ok": false, "error": "the agent chat stopped"}));
        }
        for i in &mut self.items {
            if let Item::Approval { answer: a @ None, .. } = i {
                *a = Some(false);
            }
            if let Item::Permission { answer: a @ None, .. } = i {
                *a = Some(tr!("ui.agent_chat_cancel").to_string());
            }
        }
        backend
    }

    fn stop_backend(&mut self, wait: bool) {
        if let Some(mut b) = self.prepare_stop_backend() {
            b.shutdown(wait);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn stop_backend_async(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.prepare_stop_backend().and_then(|mut b| b.shutdown_async())
    }

    /// Answer the agent's own permission question at `index` (`None`: cancelled).
    pub fn answer(&mut self, index: usize, option: Option<&str>) {
        let Some(Item::Permission { key, options, answer, plan, .. }) = self.items.get_mut(index) else { return };
        if answer.is_some() {
            return;
        }
        let chosen = option.and_then(|o| options.iter().find(|x| x.id == o));
        let label = chosen.map_or_else(|| tr!("ui.agent_chat_cancel").to_string(), |o| o.name.clone());
        *answer = Some(label);
        let key = *key;
        // A plan approved with its "allow once" answer, the one that promises the user approves
        // each change: SolidCraft asks before each from now on ([`ManualEdits`]). Another yes
        // (auto-accept, auto mode) leaves it to the permission setting again.
        // Only the plan of the message in progress: a card left from an earlier message can't
        // approve the next plan.
        if plan.is_some()
            && self.turn.is_some()
            && let Some(chosen) = chosen
            && chosen.kind.starts_with("allow")
        {
            self.manual_edits = (chosen.kind == "allow_once").then(|| ManualEdits { from: self.mode.clone(), to: None });
            self.plan_approved = true;
        }
        if let Some(b) = self.backend.as_mut() {
            b.answer_permission(key, option);
        }
    }

    /// The agent is in its plan mode, whose promise is that nothing in the design changes, and
    /// the user hasn't approved its plan yet.
    fn plans_only(&self) -> bool {
        self.mode.eq_ignore_ascii_case(PLAN_MODE) && !self.plan_approved
    }

    /// Design changes ask before they run because the user approved a plan with "manually
    /// approve edits" ([`ManualEdits`]).
    fn edits_ask(&self) -> bool {
        self.manual_edits.is_some()
    }

    /// The agent's mode was reported (or picked). Out of plan mode, a later plan mode holds the
    /// design again; manual approval follows the switch its answer asked for, and ends once the
    /// mode moves on from that.
    fn mode_reported(&mut self) {
        if !self.mode.eq_ignore_ascii_case(PLAN_MODE) {
            self.plan_approved = false;
        }
        let Some(manual) = self.manual_edits.as_mut() else { return };
        // Still in the mode it was answered in (plan), until the agent makes the switch; a
        // return to it afterwards is moving on.
        if manual.to.is_none() && self.mode == manual.from {
            return;
        }
        match &manual.to {
            None => manual.to = Some(self.mode.clone()),
            Some(to) if *to == self.mode => {}
            Some(_) => self.manual_edits = None,
        }
    }

    /// Ask the agent to sign in by itself (an "agent" login method: it opens the browser).
    pub fn authenticate(&mut self, method: &str) {
        if let Some(b) = self.backend.as_mut() {
            b.authenticate(method);
            self.state = Some(State::Starting);
        }
    }

    /// Take in what the backend reported.
    fn on_event(&mut self, e: Event) -> Option<Outcome> {
        let signed_in = match &e {
            Event::Ready { .. } => Some(true),
            Event::AuthRequired { .. } => Some(false),
            _ => None,
        };
        if let Some(signed_in) = signed_in
            && !self.running_id.is_empty()
        {
            self.login_results.insert(self.running_id.clone(), signed_in);
            // A newer chat result supersedes the old test, including one still in flight.
            self.settings.tests.remove(&self.running_id);
        }
        if matches!(e, Event::Text { .. } | Event::Tool { .. } | Event::Plan(_)) {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.persist_dirty = true;
            }
            if let Some(turn) = self.turn.as_mut() {
                turn.heard = crate::now_ms();
            }
        }
        match e {
            Event::Documents(documents) => self.documents = documents,
            Event::ToolsAvailable(available) => self.tools_available = Some(available),
            Event::Ready { agent, images } => {
                self.agent = agent;
                self.images = images;
                self.state = Some(State::Ready);
                self.picking = Some(false);
                #[cfg(not(target_arch = "wasm32"))]
                if std::mem::take(&mut self.pending_fallback_on_ready) {
                    self.restored_from_store = false;
                    self.pending_resume_seed = !self.items.is_empty();
                    if self.pending_resume_seed {
                        self.notice(tr!("ui.agent_chat_resumed_transcript"), false);
                    }
                } else if self.restored_from_store {
                    self.restored_from_store = false;
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(service) = self.pending_api_endpoint_notice.take() {
                    let notice = tr!("ui.agent_chat_resume_endpoint_notice", service = &service).to_string();
                    if !matches!(self.items.last(), Some(Item::Notice { text, error: false }) if *text == notice) {
                        self.notice(notice, false);
                    }
                }
                // Keep the mode across a new chat.
                if self.config_options.is_none()
                    && let Some(m) = self.restore_mode.take()
                    && self.modes.iter().any(|(id, _)| *id == m)
                    && let Some(b) = self.backend.as_mut()
                {
                    b.set_mode(&m);
                    self.mode = m;
                    self.mode_reported();
                }
            }
            Event::SessionId { id, cwd } => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.saved_session_id = (!id.is_empty()).then_some(id);
                    self.saved_session_cwd = (!cwd.is_empty()).then_some(cwd);
                    if !self.running_id.is_empty() {
                        self.saved_session_agent_id = Some(self.running_id.clone());
                    }
                    self.persist_dirty = true;
                }
                #[cfg(target_arch = "wasm32")]
                let _ = (id, cwd);
            }
            Event::Resumed(outcome) => {
                #[cfg(not(target_arch = "wasm32"))]
                match outcome {
                    backend::ResumeOutcome::Native => {
                        self.pending_fallback_on_ready = false;
                        self.restored_from_store = false;
                        self.pending_resume_seed = false;
                    }
                    backend::ResumeOutcome::Fallback(reason) => {
                        log::info!("agent_chat: native resume fell back to transcript seeding: {reason}");
                        // Defer clearing `restored_from_store` and emitting the notice until
                        // `Event::Ready` confirms the replacement `session/new` succeeded, so an
                        // exit before `Ready` still retains restoration state for retries.
                        self.pending_fallback_on_ready = true;
                    }
                }
                #[cfg(target_arch = "wasm32")]
                let _ = outcome;
            }
            Event::Text { thought, text } => {
                if !thought
                    && !text.trim().is_empty()
                    && let Some(turn) = self.turn.as_mut()
                {
                    turn.replied = true;
                }
                if let Some(Item::Agent { thought: t, text: last }) = self.items.last_mut()
                    && *t == thought
                {
                    last.push_str(&text);
                } else {
                    self.push(Item::Agent { thought, text });
                }
            }
            Event::Tool { id, title, kind, status, input, output } => {
                if let Some(turn) = self.turn.as_mut() {
                    turn.tool_called = true;
                }
                // Arguments too large to show or read are left with the agent.
                let input = input.filter(|v| serde_json::to_string(v).is_ok_and(|s| s.len() <= MAX_TOOL_INPUT));
                let existing = self.items.iter_mut().enumerate().rev().find(|(_, i)| matches!(i, Item::Tool { id: x, .. } if *x == id));
                if let Some((idx, Item::Tool { title: t, kind: k, status: s, input: i, output: o, .. })) = existing {
                    if let Some(v) = title {
                        *t = v;
                    }
                    if let Some(v) = kind {
                        *k = v;
                    }
                    if status.is_some() {
                        *s = status;
                    }
                    let payload_changed = input.is_some() || output.is_some();
                    if input.is_some() {
                        *i = input;
                    }
                    if output.is_some() {
                        *o = output;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if payload_changed {
                        self.transcript_cache.bump_tool_payload(self.evicted_items + idx as u64);
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = (idx, payload_changed);
                } else {
                    self.push(Item::Tool { id, title: title.unwrap_or_default(), kind: kind.unwrap_or_default(), status, input, output });
                }
            }
            Event::Plan(entries) => {
                if let Some(turn) = self.turn.as_mut() {
                    turn.current_stage = entries
                        .iter()
                        .filter(|(_, status)| status == "in_progress")
                        .flat_map(|(content, _)| content.lines())
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .map(|line| line.chars().take(MAX_STAGE_CHARS).collect());
                }
                // A plan is replaced whole: update this turn's plan where it is.
                let turn = self.items.iter().rposition(|i| matches!(i, Item::User { .. })).unwrap_or(0);
                if let Some(Item::Plan(p)) = self.items.iter_mut().skip(turn).rev().find(|i| matches!(i, Item::Plan(_))) {
                    *p = entries;
                } else {
                    self.push(Item::Plan(entries));
                }
            }
            Event::Permission { key, title, kind, options, reads, writes, plan, claude_tool } => {
                return Some(Outcome::Permission(Question { key, title, kind, options, reads, writes, plan, claude_tool }));
            }
            Event::Unasked { tool } => return Some(Outcome::Unasked { tool }),
            Event::Modes { current, available } => {
                if self.config_options.is_none() && !available.is_empty() {
                    self.modes = available;
                }
                if self.config_options.is_none() {
                    self.mode = current;
                    self.mode_reported();
                }
            }
            Event::Models { current, available } => {
                self.model_revert = None;
                if self.config_options.is_none() && !available.is_empty() {
                    if self.models_note.is_some() {
                        // The listing failed: last time's list stays, with the configured model in it.
                        for model in available {
                            if !self.models.iter().any(|m| m.id == model.id) {
                                self.models.insert(0, model);
                            }
                        }
                    } else {
                        if !self.running_endpoint.is_empty() {
                            self.models_cache.insert(self.running_endpoint.clone(), available.clone());
                        }
                        self.models = available;
                    }
                }
                if self.config_options.is_none() {
                    if current != self.model {
                        self.model_provider = None;
                    }
                    self.model = current;
                }
            }
            // Formatted here: the listing's thread has no language of its own.
            Event::ModelsNote(error) => {
                self.models_note = error.map(|error| tr!("ui.agent_chat_models_failed", error = &error).chars().take(MODELS_NOTE_CAP).collect());
            }
            Event::ModelRejected(message) => {
                let refused = self.model.clone();
                self.model_refused(&refused, &message);
                if let Some(revert) = self.model_revert.take() {
                    if revert.unlisted {
                        let refused = std::mem::take(&mut self.model);
                        self.models.retain(|m| m.id != refused);
                    }
                    self.model = revert.model;
                    self.model_provider = None;
                }
            }
            Event::ConfigOptions(options) => {
                self.apply_config_snapshot(options);
            }
            Event::ConfigOptionFinished { result, .. } => {
                self.config_pending = false;
                let typed = self.typed_model.take();
                match (result, typed) {
                    (Ok(options), _) => {
                        self.apply_config_snapshot(options);
                    }
                    // An agent's own words may not say what it refused ("Internal error").
                    (Err(message), Some(model)) => self.model_refused(&model, &message),
                    (Err(message), None) => self.notice(message, true),
                }
            }
            Event::AuthRequired { methods } => {
                self.clear_config();
                self.auth = methods;
                self.state = Some(State::NeedsAuth);
                self.picking = Some(false);
                // What was asked goes again once the login is done.
                if !self.stopped && self.queued.is_none() {
                    self.queued = self.last.take();
                    self.queued_from_control = false;
                    self.queued_control_tab = None;
                }
            }
            Event::AuthStatus(s) => self.auth_status = Some(s),
            Event::Usage(mut usage) => {
                if !usage.is_empty() {
                    let from_protocol = usage.compact_window.is_some();
                    let is_claude = self.backend.as_ref().is_some_and(|b| b.claude_code());
                    let model_win = usage.context_window.or_else(|| self.usage.and_then(|u| u.context_window));
                    let claude_cap = if !from_protocol && is_claude {
                        model_win.map(|win| acp::effective_compact_window(win, &acp::claude_compact_settings()))
                    } else {
                        None
                    };
                    if let Some(cap) = claude_cap {
                        usage.compact_window = cap;
                    }
                    match &mut self.usage {
                        Some(current) => {
                            current.merge(usage);
                            // Clear a previously cached cap if the user removed it from Claude settings.
                            if let Some(cap) = claude_cap {
                                current.compact_window = cap;
                            }
                        }
                        None => self.usage = Some(usage),
                    }
                }
            }
            Event::TurnEnded { reason } => {
                if self.state() == State::Busy {
                    self.state = Some(State::Ready);
                }
                self.ended = Some(reason.clone());
                if std::mem::take(&mut self.discard_end) {
                    return Some(Outcome::TurnEnd);
                }
                // A normal end, not Stop, a sign-in request or an error. `poll` clears this at once
                // for the shown tab while its panel is open; any other tab keeps it until seen.
                if !self.stopped && !matches!(reason.as_str(), "cancelled" | "error" | "auth") {
                    self.unread_done = true;
                }
                // A turn the agent could not finish (the provider's usage limit, or any other
                // error) keeps its task: the user can continue it when the agent can work again.
                if reason == "error" {
                    self.unfinished = self.last.clone();
                }
                match reason.as_str() {
                    "" | "auth" | "error" => {}
                    // Not a missing tool: the answer ran out of room, or the model declined (#9495).
                    "max_tokens" => self.notice(tr!("ui.agent_chat_reply_cut_off").to_string(), false),
                    "refusal" => self.notice(tr!("ui.agent_chat_reply_declined").to_string(), false),
                    _ => self.notice(format!("({reason})"), false),
                }
                return Some(Outcome::TurnEnd);
            }
            Event::Error(e) => {
                self.notice(e, true);
                match self.state() {
                    State::Starting | State::Failed => {
                        self.state = Some(State::Failed);
                        self.queued = None;
                        self.queued_from_control = false;
                        self.queued_control_tab = None;
                    }
                    s if !s.running() => {
                        self.state = Some(State::Exited);
                        self.queued = None;
                        self.queued_from_control = false;
                        self.queued_control_tab = None;
                    }
                    _ => {}
                }
            }
            Event::Exited { tail } => {
                self.clear_config();
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.pending_fallback_on_ready = false;
                    self.pending_api_endpoint_notice = None;
                }
                self.state = Some(if matches!(self.state(), State::Starting | State::Failed) { State::Failed } else { State::Exited });
                self.queued = None;
                self.queued_from_control = false;
                self.queued_control_tab = None;
                self.steering = false;
                for item in &mut self.items {
                    if let Item::Tool { status, .. } = item
                        && !matches!(status, Some(ToolStatus::Completed | ToolStatus::Failed))
                    {
                        *status = Some(ToolStatus::Failed);
                    }
                }
                let last: Vec<String> = tail.into_iter().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
                let detail = if last.is_empty() { String::new() } else { format!("\n{}", last.join("\n")) };
                self.notice(format!("{}{detail}", tr!("ui.agent_chat_exited")), true);
                self.stop_backend(false);
                return Some(Outcome::TurnEnd);
            }
        }
        None
    }
}

/// What an event asks of the app.
enum Outcome {
    /// A message was answered (or the agent stopped): the turn's bookkeeping ends.
    TurnEnd,
    /// The agent asks before running something of its own: answered by the mode, or asked.
    Permission(Question),
    /// One of Claude Code's read or write tools ran without asking ([`Event::Unasked`]): the
    /// message stops.
    Unasked { tool: String },
}

/// A permission question of the agent's, as [`Event::Permission`] brings it.
struct Question {
    key: u64,
    title: String,
    kind: Option<String>,
    options: Vec<PermissionOption>,
    reads: Option<std::path::PathBuf>,
    writes: Option<std::path::PathBuf>,
    plan: Option<String>,
    /// Which of Claude Code's own tools it is about, when its adapter says ([`acp::ClaudeCalls`]).
    claude_tool: Option<String>,
}

/// The AI features are on (the master switch in Settings → AI) and this is the desktop app.
pub fn shown(app: &SolveApp) -> bool {
    app.preferences.ai_features && cfg!(not(target_arch = "wasm32"))
}

/// The Assistant button in the application bar is shown (honours the existing preference).
pub fn app_bar_button_shown(app: &SolveApp) -> bool {
    shown(app) && app.preferences.ai_toolbar_button
}

/// The application bar's status mark, independent of panel layout and painting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssistantMark {
    Quiet,
    Ready,
    Busy,
    NeedsAuth,
    Stopped,
    Waiting(usize),
    /// The agent runs, but without SolidCraft's tools: it can't read or change the design (#12283).
    NoDesign,
}

fn assistant_mark_for(state: State, login: &str, configured: bool, waiting: usize, stopped: bool, failed: bool) -> AssistantMark {
    if waiting > 0 {
        return AssistantMark::Waiting(waiting);
    }
    if state == State::NeedsAuth {
        return AssistantMark::NeedsAuth;
    }
    if matches!(state, State::Exited | State::Failed) || stopped || failed {
        return AssistantMark::Stopped;
    }
    match state {
        State::Busy | State::Starting => AssistantMark::Busy,
        // A live session is stronger evidence than an older discovery login probe.
        State::Ready => AssistantMark::Ready,
        State::Off if configured && matches!(login, "signed_in" | "key") => AssistantMark::Ready,
        State::Off if configured && login == "signed_out" => AssistantMark::NeedsAuth,
        _ => AssistantMark::Quiet,
    }
}

pub(crate) fn assistant_mark(app: &SolveApp) -> AssistantMark {
    let chat = &app.agent_chat;
    let current = agents::current(app);
    let mark = assistant_mark_for(
        chat.state(),
        current.as_ref().map_or("", |e| e.login),
        current.is_some(),
        chat.waiting(),
        chat.stopped,
        chat.ended.as_deref() == Some("error"),
    );
    if mark == AssistantMark::Ready && chat.without_design() { AssistantMark::NoDesign } else { mark }
}

/// The mark in words: the button's tooltip names it, the overview lists it for the shown tab.
pub(crate) fn assistant_state_text(mark: AssistantMark) -> String {
    match mark {
        AssistantMark::Quiet => tr!("ui.agent_chat_state_off").to_string(),
        AssistantMark::Ready => tr!("ui.agent_chat_state_ready").to_string(),
        AssistantMark::Busy => tr!("ui.agent_chat_state_busy").to_string(),
        AssistantMark::NeedsAuth => tr!("ui.agent_chat_state_auth").to_string(),
        AssistantMark::Stopped => tr!("ui.agent_chat_state_exited").to_string(),
        AssistantMark::Waiting(count) => tr!("ui.assistant_waiting", count = &count.to_string()),
        AssistantMark::NoDesign => tr!("ui.agent_chat_state_no_design").to_string(),
    }
}

pub(crate) fn assistant_tip(app: &SolveApp, mark: AssistantMark) -> String {
    let state = assistant_state_text(mark);
    let name = match crate::keymap::display_for(app, "ui.assistant") {
        Some(key) => format!("{} ({key})", tr!("ui.assistant")),
        None => tr!("ui.assistant").to_string(),
    };
    match mark {
        AssistantMark::NoDesign => format!("{name} — {state}\n{}", app.agent_chat.no_design_hint()),
        _ => format!("{name} — {state}"),
    }
}

/// Set once by a program that runs the CLI itself when started with `--cli` (the SolidCraft app:
/// one executable is the window and the CLI on every platform).
#[cfg(not(target_arch = "wasm32"))]
static RUNS_CLI: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// This program runs the CLI when started with `--cli`, so the agent chat starts it, not a
/// `solidcraft-cli` file, as the agent's MCP server. Call before the window opens.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_runs_cli() {
    let _ = RUNS_CLI.set(());
}

/// The program and its leading arguments that run the CLI for the agent chat's MCP bridge:
/// `SOLIDCRAFT_CLI` when set, else this app's own executable with `--cli` (it is the CLI; no file
/// beside it to find or lose), else a `solidcraft-cli` found by [`find_cli`] (a host that is not
/// the app, such as tests).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn bridge_cli() -> Option<(std::path::PathBuf, Vec<String>)> {
    if let Some(p) = cli_override() {
        return Some((p, Vec::new()));
    }
    if RUNS_CLI.get().is_some()
        && let Some(exe) = std::env::current_exe().ok().filter(|p| p.is_file())
    {
        return Some((exe, vec!["--cli".to_string()]));
    }
    find_cli().map(|p| (p, Vec::new()))
}

/// `SOLIDCRAFT_CLI`, when it names a file.
#[cfg(not(target_arch = "wasm32"))]
fn cli_override() -> Option<std::path::PathBuf> {
    solidcraft_engine::geom::env::var("CLI").map(std::path::PathBuf::from).filter(|p| p.is_file())
}

/// `solidcraft-cli` next to this program, else on the search path: the command an assistant
/// outside SolidCraft is given (Help > Connect, the AI connect switch), which must outlive this
/// window.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn find_cli() -> Option<std::path::PathBuf> {
    let name = if cfg!(windows) { "solidcraft-cli.exe" } else { "solidcraft-cli" };
    if let Some(p) = cli_override() {
        return Some(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(name)))
        .filter(|p| p.is_file())
        .or_else(|| discover::find_in("solidcraft-cli", &discover::search_dirs()))
}

/// The agent's working folder ([`solidcraft_engine::recovery::assistant_dir`]), made when it isn't there.
fn working_dir() -> std::path::PathBuf {
    let d = solidcraft_engine::recovery::assistant_dir();
    #[cfg(not(target_arch = "wasm32"))]
    let _ = std::fs::create_dir_all(&d);
    d
}

/// How long news from an agent may wait for its frame. A streamed answer comes in many small
/// chunks, tens a second for minutes: one frame per chunk repaints the window for each of them.
#[cfg(not(target_arch = "wasm32"))]
const AGENT_WAKE: std::time::Duration = std::time::Duration::from_millis(100);

/// Wakes the window for news from an agent: one frame within [`AGENT_WAKE`]. egui keeps the soonest
/// repaint asked for, so every chunk that arrives before that frame shares it.
#[cfg(not(target_arch = "wasm32"))]
fn agent_wake(ctx: &egui::Context) -> Box<dyn Fn() + Send + Sync> {
    let ctx = ctx.clone();
    Box::new(move || ctx.request_repaint_after(AGENT_WAKE))
}

/// Start the agent: the chat's control endpoint for its MCP bridge if needed, the process.
#[cfg(not(target_arch = "wasm32"))]
pub fn connect(app: &mut SolveApp, ctx: &egui::Context) {
    disconnect(app);
    let entry = agents::current(app);
    let mut starter = app.agent_chat.control_starter.take();
    connect_on(&mut app.agent_chat, &mut app.preferences, &app.services, entry, starter.as_mut(), ctx);
    app.agent_chat.control_starter = starter;
}

/// [`connect`] for the conversation `chat` of any tab, shown or not (the Assistant bridge starts
/// the agent of a tab behind the shown one): the agent `entry` the caller picked for it, and the
/// window's endpoint starter, which a hidden tab's conversation does not hold itself. The caller
/// has disconnected the conversation first.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn connect_on(
    chat: &mut AgentChat,
    preferences: &mut crate::prefs::Prefs,
    services: &crate::Services,
    entry: Option<agents::Entry>,
    starter: Option<&mut ControlStarter>,
    ctx: &egui::Context,
) {
    let Some(entry) = entry else {
        chat.notice(panel::no_agents_message(), true);
        chat.state = Some(State::Failed);
        // The picker lists what to install (and, in the Flatpak, the permissions to grant).
        chat.picking = Some(true);
        return;
    };
    // An API agent's key comes from the keychain for this connection only.
    let key = if entry.kind.is_api() && entry.key {
        match services.secrets.as_ref().map(|s| s.get(&entry.id)) {
            Some(Ok(k)) => k,
            Some(Err(e)) => {
                chat.notice(tr!("ui.ai_keychain_error", error = &e), true);
                chat.state = Some(State::Failed);
                return;
            }
            None => None,
        }
    } else {
        None
    };
    let http = services.agent_http.clone();
    let http_stream = services.agent_http_stream.clone();
    if chat.tools_port.is_none()
        && let Some(start) = starter
    {
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(port) = start(tx.clone()) {
            chat.tools_port = Some(port);
            chat.tools_rx = Some(rx);
            chat.tools_tx = Some(tx);
        }
    }
    let cli = bridge_cli();
    if chat.tools_port.is_none() {
        chat.notice(tr!("ui.agent_chat_no_control"), true);
    } else if cli.is_none() {
        chat.notice(tr!("ui.agent_chat_no_cli"), true);
    }
    // Found, but it failed when asked its version (#9034): say why and how to reinstall it before
    // the system's own message arrives. It is still started, in case it only lacks `--version`.
    if let Some(hint) = entry.problem_hint() {
        chat.notice(hint, true);
    }
    let allow_paths = server_folders(entry.kind);
    let bridge = cli.zip(chat.tools_port).map(|((cli, cli_args), port)| acp::McpBridge { cli, cli_args, port, allow_paths });
    chat.tools_available = Some(bridge.is_some());
    chat.tools_bridged = bridge.is_some();
    let cwd = working_dir();
    let plans = cwd.join(acp::PLANS_FOLDER);
    tidy_plans(&plans, std::time::SystemTime::now());
    chat.plans = Some(plans);
    chat.results = acp::claude_dir().and_then(|claude| acp::claude_project_dir(&claude, &cwd));
    let start = backend::StartContext { cwd, bridge, tools: chat.tools_tx.clone(), wake: agent_wake(ctx) };
    let restoring = chat.restored_from_store && !chat.items.is_empty();
    let restoring_api = (restoring || chat.awaiting_first_resumed_turn) && !chat.items.is_empty() && entry.kind.is_api();
    let same_agent = chat.saved_session_agent_id.as_deref().is_some_and(|id| id == entry.id);
    let resume_sid = if restoring && entry.kind == agents::Kind::Acp && same_agent { chat.saved_session_id.clone() } else { None };
    let acp_fallback_now = restoring && entry.kind == agents::Kind::Acp && resume_sid.is_none();
    let api_endpoint_notice = (restoring_api && api_endpoint_differs(chat, &entry)).then(|| entry.name.clone());
    let queued_index = chat.queued.as_ref().and_then(|q| q.2);
    let api_history = if restoring_api { api_resume_history(&chat.items, queued_index) } else { Vec::new() };
    let started: Result<Box<dyn ChatBackend>, String> = match entry.kind {
        agents::Kind::Acp if entry.argv.is_empty() => Err(tr!("ui.agent_chat_none_found").to_string()),
        agents::Kind::Acp => {
            acp_client::AcpBackend::start_resuming(&entry.argv, start, resume_sid.clone()).map(|b| Box::new(b) as Box<dyn ChatBackend>)
        }
        kind @ (agents::Kind::Api | agents::Kind::Anthropic) => match http {
            Some(http) => {
                let protocol = if kind == agents::Kind::Anthropic { agents::Protocol::Anthropic } else { agents::Protocol::OpenAi };
                api_client::ApiBackend::start_resuming(
                    api_client::ApiConfig {
                        name: entry.name.clone(),
                        protocol,
                        base_url: entry.base_url.clone(),
                        model: entry.model.clone(),
                        key,
                        allow_insecure_http: entry.allow_insecure_http,
                        http,
                        http_stream,
                        request_timeout_s: entry.request_timeout_s,
                        reasoning_effort: entry.reasoning_effort.clone(),
                        openai_responses: entry.openai_responses,
                    },
                    start,
                    api_history,
                )
                .map(|b| Box::new(b) as Box<dyn ChatBackend>)
            }
            None => Err(tr!("ui.ai_no_http").to_string()),
        },
    };
    match started {
        Ok(mut b) => {
            // Keep `restored_from_store` pending until `Event::Resumed` or `Event::Ready` confirms
            // initialization succeeded, so a startup failure preserves restoration state for retries.
            chat.pending_fallback_on_ready = restoring && acp_fallback_now;
            chat.pending_api_endpoint_notice = api_endpoint_notice;
            b.set_instructions(&preferences.agent_instructions);
            chat.synced_instructions = Some(preferences.agent_instructions.clone());
            let tier = if chat.api_service_tier.as_ref().is_some_and(|c| c.agent_id == entry.id && c.endpoint == entry.base_url) {
                chat.service_tier(&entry)
            } else {
                preferences
                    .agent_service_tiers
                    .get(&entry.id)
                    .copied()
                    .filter(|t| entry.service_tiers().contains(t))
                    .unwrap_or(agents::ServiceTier::Default)
            };
            if tier != agents::ServiceTier::Default {
                b.set_service_tier(tier);
            }
            chat.api_service_tier = (tier != agents::ServiceTier::Default).then_some(ServiceTierChoice {
                agent_id: entry.id.clone(),
                endpoint: entry.base_url.clone(),
                tier,
            });
            preferences.agent_last = entry.id.clone();
            chat.take_on(b);
            chat.argv = entry.argv.clone();
            chat.running_id = entry.id.clone();
            chat.modes.clear();
            chat.mode.clear();
            chat.manual_edits = None;
            chat.plan_approved = false;
            chat.models.clear();
            chat.model.clear();
            chat.models_note = None;
            chat.model_revert = None;
            chat.running_endpoint = if entry.kind.is_api() { entry.base_url.clone() } else { String::new() };
            chat.running_kind = Some(entry.kind);
            // An endpoint's models from the last time, until the new list arrives.
            if let Some(list) = chat.models_cache.get(&chat.running_endpoint) {
                chat.models = list.clone();
                chat.model = entry.model.clone();
            }
            chat.state = Some(State::Starting);
            chat.auth.clear();
            chat.auth_status = None;
            chat.agent.clear();
            chat.usage = None;
        }
        Err(e) => {
            chat.notice(tr!("ui.agent_chat_failed_start", error = &e), true);
            chat.state = Some(State::Failed);
        }
    }
}

/// The launch, once the window is up (the desktop host; not for runs driven over `--control`):
/// Settings → AI can open the panel and connect the agent started last (#7009).
pub fn begin(app: &mut SolveApp) {
    if !shown(app) {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    restore_for_active(app);
    if app.preferences.agent_chat_open_at_start {
        app.agent_chat.open = true;
    }
    app.agent_chat.connect_at_start = app.preferences.agent_connect_at_start;
}

/// Connect at start, once the installed agents are known (the one started last may be one of
/// them). A missing agent is not swapped for another: the chat says so and shows Connection
/// failed, whose Retry starts the agent the switcher shows. Nothing waits on it: discovery and
/// the agent run in the background, and an agent connected by hand meanwhile stays.
#[cfg(not(target_arch = "wasm32"))]
fn connect_at_start(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.agent_chat.connect_at_start {
        return;
    }
    if app.agent_chat.detection.is_none() {
        refresh(app, ctx);
        return;
    }
    app.agent_chat.connect_at_start = false;
    if app.agent_chat.state.is_some() || !app.preferences.agent_connect_at_start {
        return;
    }
    if app.agent_chat.agent_id.is_none() {
        let last = app.preferences.agent_last.clone();
        if !last.is_empty() {
            if !agents::entries(app).iter().any(|e| e.id == last) {
                app.agent_chat.notice(tr!("ui.agent_chat_last_missing", agent = &last), true);
                app.agent_chat.state = Some(State::Failed);
                return;
            }
            app.agent_chat.agent_id = Some(last);
        }
    }
    connect(app, ctx);
    let primary_id = if matches!(app.agent_chat.state(), State::Starting | State::Ready | State::Busy) {
        if app.agent_chat.running_id.is_empty() { app.agent_chat.agent_id.clone().unwrap_or_default() } else { app.agent_chat.running_id.clone() }
    } else {
        String::new()
    };
    app.agent_chat.pending_model_probes = startup_probe_targets(&agents::entries(app), &primary_id, &app.preferences);
}

/// Queue background probes for configured agents whose models or ACP config options are not yet cached.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn probe_missing_agents(app: &mut SolveApp) {
    if app.agent_chat.active_model_probe.is_some() || !app.agent_chat.pending_model_probes.is_empty() {
        return;
    }
    let running_id = if matches!(app.agent_chat.state(), State::Starting | State::Ready | State::Busy) && !app.agent_chat.models.is_empty() {
        app.agent_chat.running_id.as_str()
    } else {
        ""
    };
    app.agent_chat.pending_model_probes = agents::entries(app)
        .into_iter()
        .filter(|e| {
            let needs_models = app.preferences.agent_model_cache.get(&e.id).is_none_or(|c| c.is_empty());
            let needs_configs = !e.kind.is_api() && app.preferences.agent_config_cache.get(&e.id).is_none_or(|c| c.is_empty());
            e.id != running_id && (needs_models || needs_configs) && if e.kind.is_api() { !e.base_url.trim().is_empty() } else { !e.argv.is_empty() }
        })
        .collect();
}

/// Return additional configured harnesses whose models or options should be preloaded at startup because
/// `agent_connect_at_start` is enabled and cached metadata is still missing.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn startup_probe_targets(entries: &[agents::Entry], primary_id: &str, preferences: &crate::prefs::Prefs) -> Vec<agents::Entry> {
    if !preferences.agent_connect_at_start {
        return Vec::new();
    }
    entries
        .iter()
        .filter(|e| {
            let needs_models = preferences.agent_model_cache.get(&e.id).is_none_or(|c| c.is_empty());
            let needs_configs = !e.kind.is_api() && preferences.agent_config_cache.get(&e.id).is_none_or(|c| c.is_empty());
            e.id != primary_id && (needs_models || needs_configs) && if e.kind.is_api() { !e.base_url.trim().is_empty() } else { !e.argv.is_empty() }
        })
        .cloned()
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn start_model_probe(entry: &agents::Entry, services: &crate::Services, ctx: &egui::Context) -> Option<Box<dyn ChatBackend>> {
    let key = if entry.kind.is_api() && entry.key { services.secrets.as_ref()?.get(&entry.id).ok()? } else { None };
    let start = backend::StartContext { cwd: working_dir(), bridge: None, tools: None, wake: agent_wake(ctx) };
    match entry.kind {
        agents::Kind::Acp if !entry.argv.is_empty() => {
            acp_client::AcpBackend::start(&entry.argv, start).ok().map(|b| Box::new(b) as Box<dyn ChatBackend>)
        }
        kind @ (agents::Kind::Api | agents::Kind::Anthropic) => {
            let http = services.agent_http.clone()?;
            let protocol = if kind == agents::Kind::Anthropic { agents::Protocol::Anthropic } else { agents::Protocol::OpenAi };
            api_client::ApiBackend::start(
                api_client::ApiConfig {
                    name: entry.name.clone(),
                    protocol,
                    base_url: entry.base_url.clone(),
                    model: entry.model.clone(),
                    key,
                    allow_insecure_http: entry.allow_insecure_http,
                    http,
                    http_stream: services.agent_http_stream.clone(),
                    request_timeout_s: entry.request_timeout_s,
                    reasoning_effort: entry.reasoning_effort.clone(),
                    openai_responses: entry.openai_responses,
                },
                start,
            )
            .ok()
            .map(|b| Box::new(b) as Box<dyn ChatBackend>)
        }
        _ => None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn poll_model_probes(app: &mut SolveApp, ctx: &egui::Context) {
    const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
    const CONFIG_GRACE: std::time::Duration = std::time::Duration::from_millis(600);
    if app.agent_chat.active_model_probe.is_none() && app.agent_chat.pending_model_probes.is_empty() {
        return;
    }
    if let Some(mut probe) = app.agent_chat.active_model_probe.take() {
        let mut done = probe.started.elapsed() >= PROBE_TIMEOUT;
        for event in probe.backend.poll() {
            match event {
                Event::Models { available, .. } if !available.is_empty() => {
                    cache_models_for(&mut app.preferences, &probe.agent_id, &available);
                    probe.models_cached_at.get_or_insert_with(std::time::Instant::now);
                    if !probe.is_acp {
                        done = true;
                    }
                }
                Event::Modes { current, available } if !available.is_empty() => {
                    cache_legacy_modes_for(&mut app.preferences, &probe.agent_id, &available, &current);
                    probe.configs_cached = true;
                }
                Event::ConfigOptions(options) => {
                    cache_config_options_for(&mut app.preferences, &probe.agent_id, &options);
                    if app.preferences.agent_config_cache.get(&probe.agent_id).is_some_and(|c| !c.is_empty()) {
                        probe.configs_cached = true;
                    }
                    if let Some(model_opt) = options.iter().find(|o| is_model_option(o))
                        && !model_opt.options.is_empty()
                    {
                        let models: Vec<acp::ModelInfo> = model_opt
                            .options
                            .iter()
                            .map(|o| acp::ModelInfo { id: o.value.clone(), name: o.name.clone(), description: o.description.clone() })
                            .collect();
                        cache_models_for(&mut app.preferences, &probe.agent_id, &models);
                        probe.models_cached_at.get_or_insert_with(std::time::Instant::now);
                    }
                }
                Event::AuthRequired { .. } | Event::Error(_) | Event::Exited { .. } => {
                    done = true;
                }
                _ => {}
            }
        }
        if probe.models_cached_at.is_some_and(|t| !probe.is_acp || probe.configs_cached || t.elapsed() >= CONFIG_GRACE) {
            done = true;
        }
        if done {
            probe.backend.cancel();
            probe.backend.shutdown(false);
            ctx.request_repaint();
        } else {
            app.agent_chat.active_model_probe = Some(probe);
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }
    }
    while app.agent_chat.active_model_probe.is_none() && !app.agent_chat.pending_model_probes.is_empty() {
        let entry = app.agent_chat.pending_model_probes.remove(0);
        let has_models = app.preferences.agent_model_cache.get(&entry.id).is_some_and(|c| !c.is_empty());
        let has_configs = entry.kind.is_api() || app.preferences.agent_config_cache.get(&entry.id).is_some_and(|c| !c.is_empty());
        if has_models && has_configs {
            continue;
        }
        if let Some(backend) = start_model_probe(&entry, &app.services, ctx) {
            app.agent_chat.active_model_probe = Some(ModelProbe {
                agent_id: entry.id,
                is_acp: !entry.kind.is_api(),
                backend,
                started: std::time::Instant::now(),
                models_cached_at: None,
                configs_cached: has_configs,
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            break;
        }
    }
}

/// Stop the agent (and everything it started); the conversation stays.
pub fn disconnect(app: &mut SolveApp) {
    crate::edit_in_place::forget_after_turn(app);
    let background_target = app.agent_chat.target_tab().filter(|tab| *tab != app.docs.current_tab());
    if let Some(tab) = background_target
        && let Some(slot) = app.docs.slot_for_tab_mut(tab)
    {
        app.agent_chat.disconnect_document(&mut slot.session, false);
        slot.jobs.chat_jobs.cancel_chat();
    } else {
        app.agent_chat.disconnect_document(&mut app.session, false);
    }
    app.chat_jobs.cancel_chat();
    if app.preferences.agent_shared_session {
        for slot in app.docs.background_mut() {
            slot.jobs.chat_jobs.cancel_chat();
        }
        crate::documents::release_idle_background_forms(app);
    } else if let Some(tab) = background_target {
        crate::documents::release_background_forms_for_tab(app, tab);
    }
}

/// Revoking an endpoint's HTTP consent also stops its conversations in other document tabs.
pub(super) fn disconnect_endpoint(app: &mut SolveApp, id: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    settings::forget_card_listing(&mut app.agent_chat.settings, id);
    if app.agent_chat.running_id == id {
        disconnect(app);
    }
    crate::documents::disconnect_background_endpoint(app, id);
}

/// Begin shutting down every active agent across all tabs and return join handles to wait on
/// concurrently while other exit cleanup runs (#25422).
#[cfg(not(target_arch = "wasm32"))]
pub fn begin_shutdown(app: &mut SolveApp) -> Vec<std::thread::JoinHandle<()>> {
    end_turn(app);
    let mut handles = Vec::new();
    if let Some(handle) = app.agent_chat.disconnect_document_async(&mut app.session) {
        handles.push(handle);
    }
    handles.extend(crate::documents::disconnect_background_chats_async(app));
    // Flush AFTER disconnecting active and background chats so every departing turn has run
    // `finish_turn` and recorded its `Item::Changes` summary before writing to disk.
    flush_all_chats(app);
    // A model check still running has an agent of its own.
    app.agent_chat.pending_model_probes.clear();
    if let Some(mut probe) = app.agent_chat.active_model_probe.take() {
        probe.backend.cancel();
        handles.extend(probe.backend.shutdown_async());
    }
    // Chats disconnected earlier may still be stopping their helpers: the host waits for those
    // with the rest (#23311).
    handles.extend(process::take_cleanups());
    handles
}

/// The app is quitting: end the agent and its helpers before the window goes, waiting in parallel
/// across all tabs (#25422).
pub fn shutdown(app: &mut SolveApp) {
    #[cfg(not(target_arch = "wasm32"))]
    for handle in begin_shutdown(app) {
        let _ = handle.join();
    }
    // Chats disconnected earlier may still be stopping their helpers: wait for those too (#23311).
    #[cfg(not(target_arch = "wasm32"))]
    process::finish_cleanups();
    #[cfg(target_arch = "wasm32")]
    {
        end_turn(app);
        app.agent_chat.disconnect_document(&mut app.session, true);
        crate::documents::disconnect_background_chats(app, true);
    }
}

/// Mark the origin only for this synchronous dispatch on a specific conversation and session
/// (used by background tabs executing per-tab tool calls without touching the foreground app).
pub(crate) fn with_tool_request_on<T>(
    chat: &mut AgentChat,
    session: &mut solidcraft_engine::Session,
    active: Option<&Arc<std::sync::atomic::AtomicBool>>,
    run: impl FnOnce(&mut solidcraft_engine::Session) -> T,
) -> T {
    let own = is_own_turn(chat, active);
    let before = chat
        .turn
        .as_ref()
        .filter(|_| own)
        .map(|t| (session.doc.clone(), session.document_id.clone(), t.start.clone(), t.start_undo.clone(), notes_since(session, t.began)));
    let step = if own { before_step(chat, session) } else { None };
    let result = run(session);
    after_step(chat, session, step);
    if let Some((doc, document, start, start_undo, notes)) = before
        && let Some(turn) = chat.turn.as_mut()
        && active.is_some_and(|active| Arc::ptr_eq(active, &turn.active))
    {
        if Arc::ptr_eq(&doc, &session.doc) {
            turn.start = start;
            turn.start_undo = start_undo;
        } else if document == session.document_id {
            record_feature_changes(turn, &document, &doc, &session.doc, &notes);
        } else if !turn.start.same(&start)
            && let Some(new_start) = turn.start.get::<solidcraft_engine::doc::Document>()
        {
            record_feature_changes(turn, &session.document_id, &new_start, &session.doc, &[]);
        }
    }
    result
}

fn turn_belongs_to_any_chat(app: &SolveApp, active: &Arc<std::sync::atomic::AtomicBool>) -> bool {
    if !active.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    app.agent_chat.turn.as_ref().is_some_and(|turn| Arc::ptr_eq(active, &turn.active))
        || app.docs.background_slots().any(|slot| slot.agent_chat.turn.as_ref().is_some_and(|turn| Arc::ptr_eq(active, &turn.active)))
}

/// The live Assistant turn currently executing a request on `SolveApp`, whether owned by the active
/// tab or a parked background conversation.
pub(crate) fn dispatching_turn(app: &SolveApp) -> Option<Arc<std::sync::atomic::AtomicBool>> {
    app.agent_chat.active_tool_turn.clone().or_else(|| app.agent_chat.following_document.then(|| app.agent_chat.active_turn()).flatten())
}

/// Current `target_tab` for `turn` across active and background conversations.
pub(crate) fn turn_target_tab(app: &SolveApp, turn: &Arc<std::sync::atomic::AtomicBool>) -> Option<u64> {
    if app.agent_chat.active_turn().is_some_and(|active| Arc::ptr_eq(&active, turn)) {
        return Some(app.agent_chat.target_tab().unwrap_or_else(|| app.docs.current_tab()));
    }
    app.docs.background_slots().find_map(|slot| {
        slot.agent_chat.active_turn().is_some_and(|active| Arc::ptr_eq(&active, turn)).then(|| slot.agent_chat.target_tab().unwrap_or(slot.tab))
    })
}

/// Mark the origin only for this synchronous dispatch. Deferred work carries the same trusted
/// turn flag and enters here when it applies; JSON parameters cannot opt into continuation.
pub(crate) fn with_tool_request<T>(
    app: &mut SolveApp,
    active: Option<&Arc<std::sync::atomic::AtomicBool>>,
    run: impl FnOnce(&mut SolveApp) -> T,
) -> T {
    let own = is_own_turn(&app.agent_chat, active);
    let any_turn = active.filter(|active| turn_belongs_to_any_chat(app, active)).cloned();
    // A batch may replace the design and then roll back to its checkpoint. Keep the turn's
    // original undo boundary when that happens, including edits made before the batch.
    let before = app.agent_chat.turn.as_ref().filter(|_| own).map(|t| {
        let notes = notes_since(&app.session, t.began);
        (app.session.doc.clone(), app.session.document_id.clone(), t.start.clone(), t.start_undo.clone(), t.target_tab, notes)
    });
    let previous_turn = std::mem::replace(&mut app.agent_chat.active_tool_turn, any_turn);
    let previous = std::mem::replace(&mut app.agent_chat.following_document, own);
    let step = if own { before_step(&mut app.agent_chat, &mut app.session) } else { None };
    let result = run(app);
    after_step(&mut app.agent_chat, &mut app.session, step);
    app.agent_chat.following_document = previous;
    app.agent_chat.active_tool_turn = previous_turn;
    if let Some((doc, document, start, start_undo, target_tab, notes)) = before
        && let Some(turn) = app.agent_chat.turn.as_mut()
        && active.is_some_and(|active| Arc::ptr_eq(active, &turn.active))
    {
        if Arc::ptr_eq(&doc, &app.session.doc) {
            if turn.target_tab == target_tab {
                turn.start = start;
                turn.start_undo = start_undo;
            }
        } else if document == app.session.document_id {
            record_feature_changes(turn, &document, &doc, &app.session.doc, &notes);
        } else if !turn.start.same(&start)
            && let Some(new_start) = turn.start.get::<solidcraft_engine::doc::Document>()
        {
            // A batch can start a new design and make edits in it. The new design's
            // initial features came from the file, so compare only the steps since it opened.
            record_feature_changes(turn, &app.session.document_id, &new_start, &app.session.doc, &[]);
        }
    }
    result
}

/// The agent's replacement succeeded. Keep its backend, transcript, queue, limits and validity
/// flag; subsequent edits undo in this design and picked geometry belongs to the old one.
pub(crate) fn continue_in_document(app: &mut SolveApp) {
    continue_in_session(&mut app.agent_chat, &app.session);
}

fn continue_in_session(chat: &mut AgentChat, session: &solidcraft_engine::Session) {
    chat.model_changes_shown = None;
    if let Some(turn) = chat.turn.as_mut() {
        turn.start = Revision::of(&session.doc);
        turn.start_undo = UndoMark::revision(&session.undo);
    }
    // The pills stand for the old design's geometry: take them and their marks out of the box.
    for span in pills::spans(&chat.input).into_iter().rev() {
        if chat.pills.iter().any(|p| p.id == span.id) {
            chat.input = pills::remove(&chat.input, span.start, span.end);
        }
    }
    chat.pills.clear();
    chat.selected_count = None;
    chat.hover.clear();
    chat.lit_cache = None;
    chat.gone = Gone::default();
    chat.chips_version += 1;
}

/// Group any undo steps made during the active turn into one step on `session` before switching
/// tabs (#16282).
pub(crate) fn merge_active_turn_on_session(chat: &mut AgentChat, session: &mut solidcraft_engine::Session) {
    if let Some(turn) = chat.turn.as_ref() {
        let steps = merge_turn(&mut session.undo, turn);
        if steps > 0 {
            let item = change_item(session, turn, steps);
            chat.push(item);
        }
    }
}

/// Group any undo steps made during the active turn into one step on the outgoing session before
/// switching tabs (#16282).
pub(crate) fn merge_active_turn_for_switch(app: &mut SolveApp) {
    merge_active_turn_on_session(&mut app.agent_chat, &mut app.session);
}

/// In shared-session mode, merge the active turn's undo on whichever tab currently owns
/// `target_tab` (the outgoing active tab, the incoming `slot`, or another background slot).
pub(crate) fn merge_active_turn_for_switch_with_incoming(app: &mut SolveApp, incoming: &mut solidcraft_engine::Session, incoming_tab: u64) {
    let target = app.agent_chat.target_tab();
    match target {
        Some(tab) if tab != app.docs.current_tab() => {
            if tab == incoming_tab {
                merge_active_turn_on_session(&mut app.agent_chat, incoming);
            } else if let Some(slot) = app.docs.slot_for_tab_mut(tab) {
                merge_active_turn_on_session(&mut app.agent_chat, &mut slot.session);
            }
        }
        _ => merge_active_turn_for_switch(app),
    }
}

/// Bind an active turn's `target_tab` to the currently shown tab.
pub(crate) fn rebind_turn_tab(app: &mut SolveApp) {
    let tab = app.docs.active_tab();
    if let Some(turn) = app.agent_chat.turn.as_mut() {
        turn.target_tab = Some(tab);
    }
}

/// Bind the active turn to the newly shown tab and reset its undo/context boundaries to that tab.
pub(crate) fn rebind_and_continue_in_document(app: &mut SolveApp) {
    rebind_turn_tab(app);
    continue_in_document(app);
}

/// Move a busy shared turn from a background `target_tab` onto the already-shown active tab.
pub(crate) fn switch_shared_turn_to_active_tab(app: &mut SolveApp) {
    let Some(turn_active) = app.agent_chat.active_turn() else { return };
    if let Some(old_tab) = app.agent_chat.target_tab().filter(|tab| *tab != app.docs.current_tab())
        && let Some(slot) = app.docs.slot_for_tab_mut(old_tab)
    {
        merge_active_turn_on_session(&mut app.agent_chat, &mut slot.session);
        let mut kept = std::collections::VecDeque::new();
        let mut moved = Vec::new();
        while let Some(req) = slot.jobs.chat_jobs.held.pop_front() {
            if req.chat_turn.as_ref().is_some_and(|t| Arc::ptr_eq(t, &turn_active)) {
                moved.push(req);
            } else {
                kept.push_back(req);
            }
        }
        slot.jobs.chat_jobs.held = kept;
        for req in moved.into_iter().rev() {
            app.chat_jobs.held.push_front(req);
        }
    }
    rebind_and_continue_in_document(app);
}

/// Bind the active turn to `target_tab` (kept in background without switching tabs) and reset
/// undo/context boundaries against that tab's session. Works in both shared-session and per-tab modes.
pub(crate) fn rebind_turn_to_background_tab(app: &mut SolveApp, target_tab: u64) {
    let Some(turn) = app.agent_chat.active_turn() else { return };
    rebind_turn_to_background_tab_for(app, &turn, target_tab);
}

/// Variant of [`rebind_turn_to_background_tab`] matching a specific active `turn` (on the active
/// chat or parked in a background tab if the user switched away while a background open ran).
pub(crate) fn rebind_turn_to_background_tab_for(app: &mut SolveApp, turn: &std::sync::Arc<std::sync::atomic::AtomicBool>, target_tab: u64) {
    if app.agent_chat.active_turn().is_some_and(|active| std::sync::Arc::ptr_eq(&active, turn)) {
        match app.agent_chat.target_tab() {
            Some(old_tab) if old_tab != app.docs.current_tab() => {
                if let Some(slot) = app.docs.slot_for_tab_mut(old_tab) {
                    merge_active_turn_on_session(&mut app.agent_chat, &mut slot.session);
                }
            }
            _ => merge_active_turn_for_switch(app),
        }
        if let Some(t) = app.agent_chat.turn.as_mut() {
            t.target_tab = Some(target_tab);
        }
        if target_tab == app.docs.current_tab() {
            continue_in_document(app);
        } else {
            let SolveApp { agent_chat, docs, .. } = app;
            if let Some(slot) = docs.slot_for_tab(target_tab) {
                continue_in_session(agent_chat, &slot.session);
            }
        }
        return;
    }
    let Some(owner_idx) = (0..app.docs.count())
        .find(|&idx| app.docs.slot(idx).is_some_and(|s| s.agent_chat.active_turn().is_some_and(|active| std::sync::Arc::ptr_eq(&active, turn))))
    else {
        return;
    };
    let Some(mut chat) = app.docs.slot_mut(owner_idx).map(|s| std::mem::take(&mut s.agent_chat)) else {
        return;
    };
    let owner_tab = app.docs.slot(owner_idx).map(|s| s.tab).unwrap_or(0);
    let old_tab = chat.target_tab().unwrap_or(owner_tab);
    if old_tab == app.docs.current_tab() {
        merge_active_turn_on_session(&mut chat, &mut app.session);
    } else if let Some(slot) = app.docs.slot_for_tab_mut(old_tab) {
        merge_active_turn_on_session(&mut chat, &mut slot.session);
    }
    if let Some(t) = chat.turn.as_mut() {
        t.target_tab = Some(target_tab);
    }
    if target_tab == app.docs.current_tab() {
        continue_in_session(&mut chat, &app.session);
    } else if let Some(slot) = app.docs.slot_for_tab(target_tab) {
        continue_in_session(&mut chat, &slot.session);
    }
    if let Some(slot) = app.docs.slot_mut(owner_idx) {
        slot.agent_chat = chat;
    }
}

/// When an active turn (in shared-session mode, or after opening a background tab without switching
/// away from the current tab) is working on another tab, return that tab's `(index, name)`.
/// While `Some`, the composer locks on the active tab so edits don't collide.
pub(crate) fn busy_other_tab(app: &SolveApp) -> Option<(usize, String)> {
    let target = app.agent_chat.target_tab()?;
    if target == app.docs.current_tab() {
        return None;
    }
    crate::documents::tab_index_and_name(app, target)
}

/// Whether the active turn (if any) targets the currently shown tab.
pub(crate) fn is_turn_on_active_tab(app: &SolveApp) -> bool {
    app.agent_chat.target_tab().is_none_or(|tab| tab == app.docs.current_tab())
}

/// Whether the active turn has pending/running background work on its `target_tab` while another tab
/// is shown.
pub(crate) fn is_busy_in_background(app: &SolveApp) -> bool {
    let Some(target) = app.agent_chat.target_tab() else { return false };
    if target == app.docs.current_tab() {
        return false;
    }
    app.docs.slot_for_tab(target).is_some_and(|slot| slot.jobs.chat_jobs.has_chat_work())
}

/// A newly opened tab has no conversation to displace. Move the initiating chat into it,
/// grouping the previous design's completed edits before its session is parked.
pub(crate) fn follow_new_tab(app: &mut SolveApp, switch: impl FnOnce(&mut SolveApp)) {
    if app.preferences.agent_shared_session {
        switch(app);
        return;
    }
    if !app.agent_chat.following_document {
        switch(app);
        return;
    }
    leave_hole_review(app);
    match app.agent_chat.target_tab() {
        Some(old_tab) if old_tab != app.docs.current_tab() => {
            if let Some(slot) = app.docs.slot_for_tab_mut(old_tab) {
                merge_active_turn_on_session(&mut app.agent_chat, &mut slot.session);
            }
        }
        _ => merge_active_turn_for_switch(app),
    }
    let mut chat = AgentChat::default();
    app.agent_chat.swap_document(&mut chat);
    let chat_jobs = std::mem::take(&mut app.chat_jobs);
    switch(app);
    app.agent_chat.swap_document(&mut chat);
    app.chat_jobs = chat_jobs;
    rebind_and_continue_in_document(app);
}

/// A tab switch stops this turn before its session leaves the app. Keep the backend's own
/// conversation, drafts and queue, but do not send that queue automatically on returning.
pub(crate) fn leave_document(app: &mut SolveApp) {
    if app.agent_chat.state() == State::Busy {
        cancel(app);
    }
    end_turn(app);
    let chat = &mut app.agent_chat;
    chat.steering = false;
    chat.last = None;
    chat.unfinished = None;
    // A prompt waiting for startup or sign-in has not reached the backend yet. Keep it
    // with the explicit queue so a late Ready event cannot send it on returning to the tab.
    if let Some((prompt, image, at, files, request)) = chat.queued.take() {
        let from_control = std::mem::take(&mut chat.queued_from_control);
        let control_tab = chat.queued_control_tab.take();
        if let Some(at) = at.filter(|&at| matches!(chat.items.get(at), Some(Item::User { .. }))) {
            chat.remove_item(at);
        }
        // Quotes are already written out. Keep the original picks until the user sends again.
        let Prompt { words: text, context } = prompt;
        chat.chips_version += 1;
        chat.pending.insert(0, Pending { text, image, context, files, quotes: Vec::new(), request: Some(request), from_control, control_tab });
    }
    if !chat.pending.is_empty() {
        chat.stopped = true;
    }
}

/// Most messages waiting in the queue.
const MAX_PENDING: usize = 20;
/// Said to the agent before a message that interrupted it, so it knows its last step may be
/// incomplete.
const INTERRUPT_NOTE: &str = "[The user interrupted your previous step.]";
/// Most files and folders a conversation keeps as sent by path ([`AgentChat::by_path`]).
const MAX_BY_PATH: usize = 1000;
/// Said to the agent before a task it could not finish, so it goes on with it instead of
/// starting again.
const CONTINUE_NOTE: &str = "[The previous attempt was cut short before it finished. Continue the task from where it stopped.]";
/// Most names one list of [`changed_note`] carries; the rest are counted.
const CHANGED_ITEMS: usize = 12;
/// Most diff lines shown on one Undo card; extra changes fold into a trailing "+N more" line.
const MAX_CHANGES_SUMMARY: usize = 8;

/// Structured diff between two [`solidcraft_engine::doc::Document`] snapshots, shared by
/// [`changed_note`] (for telling the agent about manual edits) and [`turn_diff_summary`] (for the
/// per-turn Undo card).
#[derive(Debug, Default)]
struct DocumentDiff {
    params: Vec<ParamChange>,
    features: Vec<FeatureChange>,
    marker: Option<MarkerChange>,
}

#[derive(Debug)]
enum ParamChange {
    Added { name: String, expr: String, model: bool },
    Edited { name: String, old: String, new: String },
    Removed { name: String, model: bool },
}

#[derive(Debug)]
enum FeatureChange {
    Added { name: String, kind: &'static str },
    Edited { name: String, kind: &'static str },
    Removed { name: String, kind: &'static str },
}

#[derive(Debug)]
enum MarkerChange {
    Before(String),
    End,
}

fn diff_documents(seen: &solidcraft_engine::doc::Document, now: &solidcraft_engine::doc::Document) -> DocumentDiff {
    use solidcraft_engine::doc::Feature;
    use std::collections::HashMap;
    if seen == now {
        return DocumentDiff::default();
    }
    let clip = |s: &str| s.chars().take(60).collect::<String>();
    let before_params: HashMap<&str, &str> = seen.params.iter().map(|p| (p.name.as_str(), p.expr.as_str())).collect();
    let after_params: HashMap<&str, &str> = now.params.iter().map(|p| (p.name.as_str(), p.expr.as_str())).collect();
    let params = now
        .params
        .iter()
        .filter_map(|p| match before_params.get(p.name.as_str()) {
            Some(old) if *old == p.expr => None,
            Some(old) => Some(ParamChange::Edited { name: clip(&p.name), old: clip(old), new: clip(&p.expr) }),
            None => Some(ParamChange::Added { name: clip(&p.name), expr: clip(&p.expr), model: p.model }),
        })
        .chain(
            seen.params
                .iter()
                .filter(|p| !after_params.contains_key(p.name.as_str()))
                .map(|p| ParamChange::Removed { name: clip(&p.name), model: p.model }),
        )
        .collect();
    let feature_name = |f: &Feature| if f.name.is_empty() { format!("#{}", f.id) } else { clip(&f.name) };
    let before_features: HashMap<u64, &Feature> = seen.features.iter().map(|f| (f.id, f)).collect();
    let after_features: HashMap<u64, &Feature> = now.features.iter().map(|f| (f.id, f)).collect();
    let features = now
        .features
        .iter()
        .filter_map(|f| match before_features.get(&f.id) {
            Some(old) if *old == f => None,
            Some(_) => Some(FeatureChange::Edited { name: feature_name(f), kind: f.kind.base_name() }),
            None => Some(FeatureChange::Added { name: feature_name(f), kind: f.kind.base_name() }),
        })
        .chain(
            seen.features
                .iter()
                .filter(|f| !after_features.contains_key(&f.id))
                .map(|f| FeatureChange::Removed { name: feature_name(f), kind: f.kind.base_name() }),
        )
        .collect();
    let marker = (seen.marker != now.marker).then(|| match now.marker.and_then(|i| now.features.get(i)) {
        Some(f) => MarkerChange::Before(feature_name(f)),
        None => MarkerChange::End,
    });
    DocumentDiff { params, features, marker }
}

/// Feature name with its kind appended when the name does not already start with the kind
/// (e.g. `MainPlate (Box)`, while `Box1` stays `Box1`).
fn feature_label(name: &str, kind: &str) -> String {
    let redundant = !kind.is_empty() && name.strip_prefix(kind).is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_ascii_alphabetic()));
    if kind.is_empty() || redundant { name.to_string() } else { format!("{name} ({kind})") }
}

/// Concise, bounded per-turn design diff lines for the Undo card: added/edited/removed features,
/// parameter changes (skipping auto-generated model parameters added or removed alongside features),
/// and History marker movement.
fn turn_diff_summary(before: &solidcraft_engine::doc::Document, after: &solidcraft_engine::doc::Document) -> Vec<String> {
    let diff = diff_documents(before, after);
    let mut lines = Vec::new();
    for feature in diff.features {
        lines.push(match feature {
            FeatureChange::Added { name, kind } => format!("+ {}", feature_label(&name, kind)),
            FeatureChange::Edited { name, kind } => format!("~ {}", feature_label(&name, kind)),
            FeatureChange::Removed { name, kind } => format!("- {}", feature_label(&name, kind)),
        });
    }
    for param in diff.params {
        match param {
            ParamChange::Added { name, expr, model: false } => lines.push(format!("+ {name} = {expr}")),
            ParamChange::Edited { name, old, new } => lines.push(format!("~ {name}: {old} -> {new}")),
            ParamChange::Removed { name, model: false } => lines.push(format!("- {name}")),
            ParamChange::Added { model: true, .. } | ParamChange::Removed { model: true, .. } => {}
        }
    }
    if let Some(marker) = diff.marker {
        lines.push(match marker {
            MarkerChange::Before(name) => format!("~ History marker before {name}"),
            MarkerChange::End => "~ History marker at end".into(),
        });
    }
    if lines.len() > MAX_CHANGES_SUMMARY {
        let kept = MAX_CHANGES_SUMMARY.saturating_sub(1);
        let more = lines.len() - kept;
        lines.truncate(kept);
        lines.push(tr!("ui.agent_chat_ctx_more", n = &more.to_string()));
    }
    lines
}

fn turn_summary(turn: &Turn, now: &solidcraft_engine::doc::Document) -> Vec<String> {
    turn.start.get::<solidcraft_engine::doc::Document>().map_or_else(Vec::new, |before| turn_diff_summary(&before, now))
}

/// Said to the agent before a message when the design is not the one its last turn left: the user
/// changed it by hand in between (#10854). Names the parameters and features that changed and
/// where the History marker went, so the agent reads the design again instead of reusing
/// positions and picks from before.
fn changed_note(seen: &solidcraft_engine::doc::Document, now: &solidcraft_engine::doc::Document) -> Option<String> {
    if seen == now {
        return None;
    }
    let list = |items: Vec<String>| {
        let more = items.len().saturating_sub(CHANGED_ITEMS);
        let mut text = items.into_iter().take(CHANGED_ITEMS).collect::<Vec<_>>().join(", ");
        if more > 0 {
            text.push_str(&format!(" and {more} more"));
        }
        text
    };
    let diff = diff_documents(seen, now);
    let mut parts = Vec::new();
    let params: Vec<String> = diff
        .params
        .into_iter()
        .map(|p| match p {
            ParamChange::Edited { name, old, new } => format!("{name} {old} -> {new}"),
            ParamChange::Added { name, expr, .. } => format!("{name} = {expr} (new)"),
            ParamChange::Removed { name, .. } => format!("{name} (removed)"),
        })
        .collect();
    if !params.is_empty() {
        parts.push(format!("parameters: {}", list(params)));
    }
    let features: Vec<String> = diff
        .features
        .into_iter()
        .map(|f| match f {
            FeatureChange::Edited { name, .. } => format!("{name} (edited)"),
            FeatureChange::Added { name, .. } => format!("{name} (new)"),
            FeatureChange::Removed { name, .. } => format!("{name} (removed)"),
        })
        .collect();
    if !features.is_empty() {
        parts.push(format!("features: {}", list(features)));
    }
    if let Some(marker) = diff.marker {
        parts.push(match marker {
            MarkerChange::Before(name) => format!("the History marker is now before {name}, so it and the features after it are rolled back"),
            MarkerChange::End => "the History marker is now at the end".into(),
        });
    }
    let what = if parts.is_empty() { String::new() } else { format!(" ({})", parts.join("; ")) };
    Some(format!(
        "[The user changed the design by hand since your last reply{what}. Read it again before you reuse positions, edge or face picks or sizes from earlier in this chat.]"
    ))
}

/// Said to the agent when a shared conversation switched to a different design tab since its last
/// completed turn (#16282), so it inspects the active tab instead of reusing picks from another design.
fn switched_design_note(prev_name: &str, now_name: &str, now_path: Option<&str>) -> String {
    let at = now_path.map(|p| format!(" ({p})")).unwrap_or_default();
    format!(
        "[The active design tab changed from \"{prev_name}\" to \"{now_name}\"{at}. Read it again before you reuse positions, body names, edge or face picks, or sizes from earlier in this chat.]"
    )
}

/// Work out again which chips point at things that have left the design, when the design or the
/// chips changed since last time.
pub fn refresh_gone(app: &mut SolveApp) {
    let key = (app.session.uid, Arc::as_ptr(&app.session.doc) as usize, app.session.revision, app.agent_chat.chips_version);
    let gone = &app.agent_chat.gone;
    if gone.key == Some(key) && gone.cuts.iter().all(|(e, gone)| context::cut_is_gone(&app.session, e) == *gone) {
        return;
    }
    let mut names = context::NameCache::new();
    let mut sent = std::collections::HashMap::new();
    for (n, item) in app.agent_chat.items.iter().enumerate() {
        if let Item::User { context, .. } = item
            && !context.items.is_empty()
        {
            sent.insert(n, context.items.iter().map(|e| context::is_gone(&app.session, e, &mut names)).collect());
        }
    }
    let mut flags = |c: &Context| c.items.iter().map(|e| context::is_gone(&app.session, e, &mut names)).collect::<Vec<_>>();
    let pending = app.agent_chat.pending.iter().map(|p| flags(&p.context)).collect();
    let (pills, historical) = app
        .agent_chat
        .pills
        .iter()
        .map(|p| {
            let gone = flags(&p.context);
            (gone.contains(&true), context::historical_vertex(&p.context, &gone, None))
        })
        .unzip();
    let messages = app.agent_chat.items.iter().filter_map(|item| if let Item::User { context, .. } = item { Some(context) } else { None });
    let entries = messages
        .chain(app.agent_chat.pending.iter().map(|p| &p.context))
        .chain(app.agent_chat.pills.iter().map(|p| &p.context))
        .flat_map(|c| &c.items);
    let cuts = entries.filter(|e| e.sels.first().is_some_and(|x| x.cut().is_some()));
    let cuts = cuts.map(|e| (e.clone(), context::cut_is_gone(&app.session, e))).collect();
    app.agent_chat.gone = Gone { key: Some(key), sent, pills, pending, historical, cuts };
}

/// What the open chat's chips name of a section's cut, as far as it is not known to be gone.
pub(crate) fn chip_cuts(app: &SolveApp) -> impl Iterator<Item = &solidcraft_engine::Sel> {
    let cuts = if app.agent_chat.open { &app.agent_chat.gone.cuts[..] } else { &[] };
    cuts.iter().filter(|(_, gone)| !gone).filter_map(|(e, _)| e.sels.first())
}

/// What the chip under the pointer stands for, to light up in the model.
pub fn hovered_chip(app: &SolveApp) -> &[solidcraft_engine::Sel] {
    &app.agent_chat.hover
}

/// Light what the pill, chip, or entity link the panel found under the pointer stands for
/// ([`panel::Hovered`]), in the design as it is now, and nothing when the pointer is on none. Run
/// by the host after the panel is drawn; the model view reads it with [`hovered_chip`].
pub fn light_hovered(app: &mut SolveApp) {
    use panel::Hovered;
    entity_links::expire_hover(app);
    let Some(hovered) = app.agent_chat.hovered.clone() else {
        app.agent_chat.hover.clear();
        return;
    };
    if let Hovered::Entity(entity) = hovered {
        app.agent_chat.hover.clear();
        entity_links::apply_hover(app, &entity);
        return;
    }
    let mut cache = app.agent_chat.lit_cache.take();
    let chat = &app.agent_chat;
    // The context of a sent message (`sent`) or of a queued one, by its place.
    let message = |sent: bool, at: usize| {
        if sent {
            match chat.items.get(at) {
                Some(Item::User { context, .. }) => Some(context),
                _ => None,
            }
        } else {
            chat.pending.get(at).map(|p| &p.context)
        }
    };
    let entries: Vec<&context::Entry> = match hovered {
        Hovered::Pill(id) => chat.pills.iter().find(|p| p.id == id).map(|p| p.context.items.iter().collect()).unwrap_or_default(),
        Hovered::Group { sent, at, group } => message(sent, at).map(|c| c.items.iter().filter(|i| i.group == group).collect()).unwrap_or_default(),
        Hovered::Item { sent, at, item } => message(sent, at).and_then(|c| c.items.get(item)).into_iter().collect(),
        Hovered::Entity(_) => Vec::new(),
    };
    let sels = lit(&mut cache, &app.session, entries.into_iter());
    app.agent_chat.lit_cache = cache;
    app.agent_chat.hover = sels;
}

/// What the entries stand for in the design as it is now, to light up (see `context::current_sels`).
///
/// Worked out again only when the design or the entries change (`cache` keeps the last answer):
/// while the pointer rests on a pill this is asked every frame.
pub(crate) fn lit<'a>(
    cache: &mut Option<(u64, Vec<solidcraft_engine::Sel>)>,
    session: &solidcraft_engine::Session,
    entries: impl Iterator<Item = &'a context::Entry>,
) -> Vec<solidcraft_engine::Sel> {
    use std::hash::{Hash, Hasher};
    let entries: Vec<&context::Entry> = entries.collect();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (session.uid, Arc::as_ptr(&session.doc) as usize, session.revision).hash(&mut hasher);
    for e in &entries {
        // What it stands for too: two entries that read the same can point at different things
        // (an entry without persistent names lights its selection as it was picked). `Sel` holds
        // floats, so its text stands in for it.
        (&e.label, &e.detail, e.group, &e.names, &e.vertex_document, format!("{:?}", e.sels)).hash(&mut hasher);
        context::cut_is_gone(session, e).hash(&mut hasher);
    }
    let key = hasher.finish();
    if let Some((cached, sels)) = cache.as_ref()
        && *cached == key
    {
        return sels.clone();
    }
    let mut names = context::NameCache::new();
    let sels: Vec<solidcraft_engine::Sel> = entries.iter().flat_map(|e| context::current_sels(session, e, &mut names)).collect();
    *cache = Some((key, sels.clone()));
    sels
}

/// How many things the selection is, counting what was clicked (the two halves of a rim are one).
pub fn selected_count(app: &mut SolveApp) -> usize {
    if let Some(count) = known_count(app) {
        return count;
    }
    let count = context::selection_count(&app.session, &app.session.selection);
    let doc = (app.session.uid, Arc::as_ptr(&app.session.doc) as usize);
    app.agent_chat.selected_count = Some((app.session.selection.clone(), doc, count));
    count
}

/// [`selected_count`] where the app is only read: counted anew unless it is known.
pub(crate) fn count_selected(app: &SolveApp) -> usize {
    known_count(app).unwrap_or_else(|| context::selection_count(&app.session, &app.session.selection))
}

/// The count [`selected_count`] last kept, while the selection and the design are what they were.
fn known_count(app: &SolveApp) -> Option<usize> {
    // A whole-body selection counts the bodies it covers (they come and go with Hide and Show).
    if app.session.all_bodies_selected() {
        return Some(app.session.selected_count().unwrap_or(0));
    }
    let doc = (app.session.uid, Arc::as_ptr(&app.session.doc) as usize);
    let (selection, at, count) = app.agent_chat.selected_count.as_ref()?;
    (*at == doc && *selection == app.session.selection).then_some(*count)
}

/// Open the picker for a pill in the next message, which goes at character `at` of the box (its end
/// when not given). Nothing happens while another tool or dialog is open.
pub fn start_pick(app: &mut SolveApp, at: Option<usize>) {
    if app.dialog.is_none() {
        app.agent_chat.pick_at = at;
        app.dialog = Some(crate::dialogs::Dialog::chat_context());
    }
}

/// The picker's OK: what its inputs hold becomes a pill in the box, where the pick was started.
/// Nothing picked, nothing added.
pub(crate) fn pick_done(app: &mut SolveApp, d: &crate::dialogs::Dialog) -> Result<(), String> {
    let mut picked: Vec<solidcraft_engine::Sel> = Vec::new();
    for sel in d.inputs.iter().flat_map(|i| i.items.iter()) {
        if !picked.contains(sel) {
            picked.push(sel.clone());
        }
    }
    let context = context::describe(&mut app.session, &picked);
    if context.is_empty() {
        return Ok(());
    }
    let chat = &mut app.agent_chat;
    chat.next_pill = chat.next_pill.max(chat.pills.iter().map(|p| p.id).max().unwrap_or(0)) + 1;
    let id = chat.next_pill;
    let label = context.group_label();
    let at = chat.pick_at.take().unwrap_or_else(|| chat.input.chars().count());
    chat.caret_to = Some(pills::insert(&mut chat.input, at, &pills::marker(id, &label)));
    chat.pills.push(Pill { id, label, context });
    chat.chips_version += 1;
    Ok(())
}

/// The pills still in the text, with their markers made 1, 2, 3 in reading order: the text to send
/// and what the pills stand for, as the context of the message. Pills whose marker was deleted are
/// dropped.
fn place_pills(chat: &mut AgentChat, text: String) -> (String, Context) {
    let pills = std::mem::take(&mut chat.pills);
    let known: Vec<(u32, String)> = pills.iter().map(|p| (p.id, p.label.clone())).collect();
    let (text, order) = pills::renumber(&text, &known);
    let mut context = Context::default();
    for (n, old) in order.iter().enumerate() {
        if let Some(pill) = pills.iter().find(|p| p.id == *old) {
            context.merge(pill.context.clone().in_group(u32::try_from(n + 1).unwrap_or(u32::MAX), &pill.label));
        }
    }
    // What the box still holds marks of stays (a message sent from elsewhere, like the control
    // channel, does not take the box's picks with it).
    let in_box = pills::spans(&chat.input);
    chat.pills = pills.into_iter().filter(|p| in_box.iter().any(|s| s.id == p.id)).collect();
    chat.chips_version += 1;
    (text, context)
}

/// Active composer pills currently referenced in `chat.input`, deduplicated in reading order and
/// renumbered `1..N`. Pills whose marker was deleted from the input box are excluded.
fn active_composer_pills(chat: &AgentChat) -> Vec<(u32, &Pill)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for span in pills::spans(&chat.input) {
        if !seen.insert(span.id) {
            continue;
        }
        if let Some(pill) = chat.pills.iter().find(|p| p.id == span.id && !p.context.is_empty()) {
            let new_id = u32::try_from(out.len() + 1).unwrap_or(u32::MAX);
            out.push((new_id, pill));
        }
    }
    out
}

/// Structured JSON entries for the validated, active composer context pills, renumbered `1..N` in
/// reading order.
pub(crate) fn composer_context_json(app: &SolveApp) -> Vec<Value> {
    active_composer_pills(&app.agent_chat)
        .into_iter()
        .map(|(new_id, pill)| {
            let items: Vec<Value> = pill
                .context
                .items
                .iter()
                .map(|i| {
                    let mut i = i.clone();
                    i.resolve_vertex_for_agent(&app.session);
                    json!({
                        "label": i.label,
                        "detail": i.detail,
                        "names": i.names,
                    })
                })
                .collect();
            json!({
                "id": new_id,
                "label": pill.label,
                "items": items,
            })
        })
        .collect()
}

/// Insert a quoted excerpt from an Assistant reply at the start of the composer as a compact
/// quote pill, clear any active label selection, and focus the composer so the user can type
/// immediately after it.
pub fn quote_selection(app: &mut SolveApp, ctx: &egui::Context, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
    let chat = &mut app.agent_chat;
    #[cfg(not(target_arch = "wasm32"))]
    chat.quote_anchor.clear();
    chat.next_quote = chat.next_quote.max(chat.quotes.iter().map(|q| q.id).max().unwrap_or(0)) + 1;
    let id = chat.next_quote;
    let label = pills::quote_label(trimmed);
    let known: Vec<u32> = chat.quotes.iter().map(|q| q.id).collect();
    let at = pills::leading_quote_insert_pos(&chat.input, &known);
    let marker = pills::quote_marker(id, &label);
    chat.caret_to = Some(pills::insert(&mut chat.input, at, &marker));
    chat.input_chars = chat.input.chars().count();
    chat.quotes.push(QuotePill { id, label, full_text: trimmed.to_string() });
    #[cfg(not(target_arch = "wasm32"))]
    ctx.memory_mut(|m| m.request_focus(panel::input_id()));
    ctx.request_repaint();
}

/// The quote pills still in `text`, renumbered 1, 2, 3 in reading order, and their corresponding
/// [`QuotePill`] records. Deleted quote pills are dropped; markers still in `chat.input` stay.
fn place_quotes(chat: &mut AgentChat, text: String) -> (String, Vec<QuotePill>) {
    let quotes = std::mem::take(&mut chat.quotes);
    let known: Vec<(u32, String)> = quotes.iter().map(|q| (q.id, q.label.clone())).collect();
    let (text, order) = pills::renumber_quotes(&text, &known);
    let kept: Vec<QuotePill> = order
        .into_iter()
        .enumerate()
        .filter_map(|(n, old)| {
            quotes.iter().find(|q| q.id == old).map(|q| QuotePill {
                id: u32::try_from(n + 1).unwrap_or(u32::MAX),
                label: q.label.clone(),
                full_text: q.full_text.clone(),
            })
        })
        .collect();
    let in_box = pills::quote_spans(&chat.input);
    chat.quotes = quotes.into_iter().filter(|q| in_box.iter().any(|s| s.id == q.id)).collect();
    (text, kept)
}

fn blockquote(full_text: &str) -> String {
    full_text.trim().lines().map(|line| if line.trim().is_empty() { ">".to_string() } else { format!("> {line}") }).collect::<Vec<_>>().join("\n")
}

/// Expand quote pills in `text` into Markdown blockquotes for the backend prompt while leaving
/// selection pill markers (`«n: …»`) intact for [`context::with_context`].
pub(super) fn format_prompt_with_quotes(text: &str, quotes: &[QuotePill]) -> String {
    if quotes.is_empty() {
        return text.to_string();
    }
    let spans: Vec<(pills::Span, &QuotePill)> =
        pills::quote_spans(text).into_iter().filter_map(|span| quotes.iter().find(|q| q.id == span.id).map(|q| (span, q))).collect();
    if spans.is_empty() {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut cursor = 0;
    let mut all_leading = true;
    for (span, _) in &spans {
        if chars.get(cursor..span.start).is_none_or(|slice| slice.iter().any(|c| !c.is_whitespace())) {
            all_leading = false;
            break;
        }
        cursor = span.end;
    }
    if all_leading {
        let blockquotes = spans.iter().map(|(_, q)| blockquote(&q.full_text)).collect::<Vec<_>>().join("\n\n");
        let rest: String = chars.get(cursor..).unwrap_or_default().iter().collect();
        let rest = rest.trim_start();
        if rest.is_empty() {
            return blockquotes;
        }
        return format!("{blockquotes}\n\n{rest}");
    }
    let mut blockquotes = Vec::with_capacity(spans.len());
    let mut body = String::new();
    let mut at = 0;
    for (span, q) in &spans {
        body.extend(chars.get(at..span.start).unwrap_or_default());
        body.push_str(&format!("[Quote {}]", q.id));
        let bq = blockquote(&q.full_text);
        if spans.len() > 1 {
            blockquotes.push(format!("> [{}]\n{bq}", q.id));
        } else {
            blockquotes.push(bq);
        }
        at = span.end;
    }
    body.extend(chars.get(at..).unwrap_or_default());
    let blockquotes = blockquotes.join("\n\n");
    let body = body.trim();
    if body.is_empty() { blockquotes } else { format!("{blockquotes}\n\n{body}") }
}

/// Send what the user typed: now if the agent is ready, queued behind the running message if it
/// is working, else once it is ready (starting it if needed).
pub fn send(app: &mut SolveApp, ctx: &egui::Context, text: String) {
    // A message waits for its files: the words go back in the box until they are read.
    if !app.agent_chat.loading.is_empty() {
        if app.agent_chat.input.trim().is_empty() {
            app.agent_chat.input = text;
        }
        app.agent_chat.notice(tr!("ui.agent_chat_files_loading"), false);
        return;
    }
    let text: String = text.chars().take(MAX_PROMPT).collect();
    // Files alone make a message.
    if text.trim().is_empty() && app.agent_chat.attachments.is_empty() {
        return;
    }
    let text = if text.trim().is_empty() { String::new() } else { text };
    // No room in the queue: the words (and their picks) stay in the box.
    if app.agent_chat.state() == State::Busy && app.agent_chat.pending.len() >= MAX_PENDING {
        if app.agent_chat.input.trim().is_empty() {
            app.agent_chat.input = text;
        }
        // The files stay on the chips for when there is room.
        app.agent_chat.notice(tr!("ui.agent_chat_queue_full"), false);
        return;
    }
    let image = app.agent_chat.attach_view && app.agent_chat.images;
    // The selection is read now, when the user sends, not when a queued message finally goes.
    // What was picked goes first, then what is selected (without what was picked twice).
    let (text, mut context) = place_pills(&mut app.agent_chat, text);
    let (text, quotes) = place_quotes(&mut app.agent_chat, text);
    if *app.agent_chat.attach_selection {
        let mut selected = context::describe_selection(&mut app.session);
        // A pick that is also selected stays one item, under its pill, marked as attached too.
        for item in &mut context.items {
            if selected.items.iter().any(|i| item.same_item(i)) {
                item.attached = true;
            }
        }
        selected.items.retain(|i| !context.items.iter().any(|c| c.same_item(i)));
        context.merge(selected);
    }
    if app.agent_chat.state() == State::Busy {
        let chat = &mut app.agent_chat;
        let files = std::mem::take(&mut chat.attachments);
        chat.chips_version += 1;
        chat.pending.push(Pending { text, image, context, files, quotes, request: None, from_control: false, control_tab: None });
        return;
    }
    let files = std::mem::take(&mut app.agent_chat.attachments);
    // Messages left waiting by Stop go first, in one prompt with this one.
    if !app.agent_chat.pending.is_empty() {
        app.agent_chat.pending.push(Pending { text, image, context, files, quotes, request: None, from_control: false, control_tab: None });
        send_queue(app, ctx, false);
        return;
    }
    let request = typed_request(&text);
    submit(app, ctx, text, image, context, files, quotes, request, false);
}

/// Put `text` in the conversation and send it with its files (`interrupted`: the agent is told it
/// cut in on its previous step).
#[allow(clippy::too_many_arguments)]
fn submit(
    app: &mut SolveApp,
    ctx: &egui::Context,
    text: String,
    image: bool,
    context: Context,
    files: Vec<attach::Attachment>,
    quotes: Vec<QuotePill>,
    request: String,
    interrupted: bool,
) {
    // Attached pictures show as thumbnails with the viewer, as the view's picture does; the other
    // files are listed by name.
    let pictures = files
        .iter()
        .filter_map(|f| match &f.content {
            attach::Content::Picture { bytes, .. } => Some(Picture::shared(Arc::clone(bytes), f.name.clone(), false)),
            _ => None,
        })
        .collect();
    app.agent_chat.push(Item::User {
        text: text.clone(),
        image,
        pictures,
        context: context.clone(),
        files: files.iter().filter(|f| !f.is_picture()).map(|f| f.name.clone()).collect(),
        quotes: quotes.clone(),
    });
    app.agent_chat.chips_version += 1;
    // Persist the user's prompt once at turn start so mid-turn streaming never needs to rewrite
    // the full transcript every 1.5 s while still keeping the sent prompt safe on disk.
    #[cfg(not(target_arch = "wasm32"))]
    persist_active_now(app);
    // The message's place in the conversation: its picture is kept there when it is taken.
    let at = app.agent_chat.items.len().checked_sub(1);
    // The agent gets the quoted text as blockquotes and the selection as text after the message;
    // the conversation shows compact pills and chips.
    let words = format_prompt_with_quotes(&text, &quotes).chars().take(MAX_PROMPT).collect();
    let prompt = Prompt { words, context };
    match app.agent_chat.state() {
        State::Ready => start_turn_with(app, prompt, image, at, files, Some(request), interrupted.then_some(INTERRUPT_NOTE)),
        s => {
            app.agent_chat.queued = Some((prompt, image, at, files, request));
            app.agent_chat.queued_from_control = false;
            app.agent_chat.queued_control_tab = None;
            #[cfg(not(target_arch = "wasm32"))]
            if !s.running() {
                connect(app, ctx);
            }
            #[cfg(target_arch = "wasm32")]
            let _ = (s, ctx);
        }
    }
}

/// Send the queued messages as one prompt, in order.
fn send_queue(app: &mut SolveApp, ctx: &egui::Context, interrupted: bool) {
    let max = if takes_paths(app) { attach::MAX_ON_MESSAGE } else { attach::MAX_FILES };
    let chat = &mut app.agent_chat;
    chat.pending_edit = None;
    if chat.pending.is_empty() {
        return;
    }
    let all = std::mem::take(&mut chat.pending);
    let image = all.iter().any(|p| p.image);
    let mut files = Vec::new();
    let mut context = Context::default();
    let mut quotes = Vec::new();
    let mut texts = Vec::new();
    let mut requests = Vec::new();
    for p in all {
        // Each message's pills and quotes are numbered from 1: the later ones follow the earlier ones' numbers.
        let by = context.last_group();
        let quote_by = quotes.iter().map(|q: &QuotePill| q.id).max().unwrap_or(0);
        files.extend(p.files);
        context.merge(p.context.shifted(by));
        for q in p.quotes {
            quotes.push(QuotePill { id: q.id.saturating_add(quote_by), label: q.label, full_text: q.full_text });
        }
        let request = p.request.unwrap_or_else(|| typed_request(&p.text));
        if !request.is_empty() {
            requests.push(request);
        }
        if !p.text.trim().is_empty() {
            let shifted = pills::shift(&p.text, by);
            texts.push(pills::shift_quotes(&shifted, quote_by));
        }
    }
    let request = typed_request(&requests.join("\n\n"));
    // One message carries at most MAX_FILES files (MAX_ON_MESSAGE to a coding agent, of which the
    // contents of MAX_FILES go with it); the rest are named, not sent.
    let (files, left) = within_caps(files, max);
    if !left.is_empty() {
        let max = if files.len() >= max { max } else { attach::MAX_FILES }.to_string();
        chat.notice(tr!("ui.agent_chat_files_left_out", max = &max, files = &left.join(", ")), true);
    }
    let text = texts.join("\n\n");
    let text: String = text.chars().take(MAX_PROMPT).collect();
    submit(app, ctx, text, image, context, files, quotes, request, interrupted);
}

/// The files that fit on one message, in order, and the names of those that don't: past `max` in
/// all, or past [`attach::MAX_FILES`] whose contents go with it.
fn within_caps(files: Vec<attach::Attachment>, max: usize) -> (Vec<attach::Attachment>, Vec<String>) {
    let (mut kept, mut left, mut sent) = (Vec::new(), Vec::new(), 0);
    for f in files {
        if kept.len() >= max || (!f.by_place() && sent >= attach::MAX_FILES) {
            left.push(f.name);
            continue;
        }
        sent += usize::from(!f.by_place());
        kept.push(f);
    }
    (kept, left)
}

/// Send now: stop the running step and send the queue as the next prompt once the agent has said
/// it stopped (its note tells the agent it was interrupted). With nothing running, sends the queue.
pub fn send_now(app: &mut SolveApp, ctx: &egui::Context) {
    if app.agent_chat.pending.is_empty() {
        return;
    }
    if app.agent_chat.state() == State::Busy {
        app.agent_chat.steering = true;
        app.agent_chat.stopped = false;
        interrupt(app);
    } else {
        send_queue(app, ctx, false);
    }
}

/// Continue the task the agent could not finish (the provider's usage limit, or any other
/// error): it goes again, with a note that says it was cut short. The conversation does not
/// repeat it: the task is the one that is already there.
pub fn continue_task(app: &mut SolveApp) {
    if app.agent_chat.state() != State::Ready {
        return;
    }
    let Some((text, image, at, files, request)) = app.agent_chat.unfinished.take() else {
        return;
    };
    // The task's place in the conversation is where its picture is kept: it is only still there
    // when the conversation has not changed since.
    let at = at.filter(|&at| matches!(app.agent_chat.items.get(at), Some(Item::User { .. })));
    start_turn_with(app, text, image, at, files, Some(request), Some(CONTINUE_NOTE));
}
/// New chat: stop what runs (as Stop does), clear the conversation and the queue, and start a
/// fresh session with the selected agent; the agent and its mode stay. A script or batch it stops
/// halfway is undone; the design's undo history is otherwise untouched.
pub fn new_chat(app: &mut SolveApp) {
    new_chat_inner(app, true);
}

/// Reset an unused/idle chat in place when replacing a blank tab with a newly opened design:
/// never touches the incoming design's persisted conversation on disk.
pub(crate) fn reset_empty_in_place(app: &mut SolveApp) {
    new_chat_inner(app, false);
}

fn new_chat_inner(app: &mut SolveApp, archive_existing: bool) {
    let background_target = app.agent_chat.target_tab().filter(|tab| *tab != app.docs.current_tab());
    let running = app.agent_chat.state() == State::Busy;
    if running {
        cancel(app);
    }
    decline_all(app, "the chat was cleared");
    app.chat_jobs.cancel_all();
    if app.preferences.agent_shared_session {
        for slot in app.docs.background_mut() {
            slot.jobs.chat_jobs.cancel_all();
        }
    }
    let taken_back = take_back_running_call(app);
    end_turn(app);
    if app.preferences.agent_shared_session {
        crate::documents::release_idle_background_forms(app);
    } else if let Some(tab) = background_target {
        crate::documents::release_background_forms_for_tab(app, tab);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let saved_tier_choice =
        agents::current(app).filter(|e| e.id == app.agent_chat.running_id && e.base_url == app.agent_chat.running_endpoint).and_then(|e| {
            let tier = app.preferences.agent_service_tiers.get(&e.id).copied().filter(|t| e.service_tiers().contains(t))?;
            (tier != agents::ServiceTier::Default).then_some(ServiceTierChoice { agent_id: e.id, endpoint: e.base_url, tier })
        });
    #[cfg(not(target_arch = "wasm32"))]
    if archive_existing && let Err(e) = archive_active_before_clear(app) {
        log::warn!("agent_chat store: archive failed before new chat: {e}");
        app.agent_chat.confirm_new = false;
        app.agent_chat.notice(solidcraft_ui_text::format("ui.agent_chat_archive_failed", &[("error", &e)]), true);
        return;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = archive_existing;
    let chat = &mut app.agent_chat;
    chat.confirm_new = false;
    #[cfg(not(target_arch = "wasm32"))]
    {
        chat.export_tools = None;
        chat.history_open = false;
        chat.history_confirm_open = None;
        chat.conv_id = store::new_conversation_id();
        chat.disk_stamp = None;
        chat.conv_created_at = store::unix_ms_now();
        chat.persist_dirty = false;
        chat.persist_failures = 0;
        chat.restored_from_store = false;
        chat.saved_session_id = None;
        chat.saved_session_agent_id = None;
        chat.saved_session_cwd = None;
        chat.saved_agent_base_url = None;
        chat.saved_fingerprint = None;
        chat.saved_config_choices.clear();
        chat.has_saved_on_disk = false;
        chat.discarding_for_close = false;
        if !archive_existing {
            chat.fallback_unsaved_id = None;
        }
        chat.pending_resume_seed = false;
        chat.check_stale_design = false;
        chat.pending_fallback_on_ready = false;
        chat.awaiting_first_resumed_turn = false;
        chat.pending_api_endpoint_notice = None;
    }
    chat.items.clear();
    chat.reset_scroll();
    chat.evicted_items = 0;
    chat.model_changes_shown = None;
    chat.all_selected = false;
    chat.times.clear();
    chat.turn_warning = None;
    chat.usage = None;
    chat.gallery = None;
    chat.chips_version += 1;
    chat.pending.clear();
    #[cfg(not(target_arch = "wasm32"))]
    {
        chat.persisted_draft_hash = draft_hash(chat);
    }
    chat.attachments.clear();
    chat.by_path.clear();
    chat.loading.clear();
    chat.pending_edit = None;
    chat.queued = None;
    chat.queued_from_control = false;
    chat.queued_control_tab = None;
    chat.last = None;
    chat.unfinished = None;
    chat.steering = false;
    chat.stopped = false;
    chat.unread_done = false;
    chat.ended = None;
    chat.seen = None;
    chat.seen_design = None;
    #[cfg(not(target_arch = "wasm32"))]
    chat.transcript_cache.clear();
    chat.discard_end |= running;
    chat.model_revert = None;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let tier = saved_tier_choice.as_ref().map_or(agents::ServiceTier::Default, |c| c.tier);
        chat.api_service_tier = saved_tier_choice;
        if let Some(b) = chat.backend.as_mut() {
            b.set_service_tier(tier);
        }
    }
    if matches!(chat.state(), State::Ready | State::Busy) {
        chat.restore_mode = Some(chat.mode.clone()).filter(|m| !m.is_empty());
        chat.manual_edits = None;
        chat.plan_approved = false;
        chat.state = Some(State::Starting);
        if let Some(b) = chat.backend.as_mut() {
            // Instructions edited since the last session apply from this one on.
            b.set_instructions(&app.preferences.agent_instructions);
            chat.synced_instructions = Some(app.preferences.agent_instructions.clone());
            b.new_session();
        }
    }
    chat.clear_config();
    if let Some(text) = taken_back {
        chat.notice(text, false);
    }
}

/// Add the folders a request of a model that reaches files only through the app
/// (`ControlRequest::app_only`) may use to its `allow_paths`: the chat's own working folder `work`,
/// where it works and saves (#34299), and the folders configured in Assistant preferences
/// (`agent_allowed_paths`, #20326). Folders the request names itself are kept. An agent program
/// gets none: it has the machine already, under its own permissions.
fn add_chat_folders(params: &mut Value, work: &std::path::Path, allowed: &[String]) {
    let Some(o) = params.as_object_mut() else { return };
    let mut add = vec![json!(work.to_string_lossy())];
    add.extend(configured_allow_paths(allowed).iter().map(|p| json!(p.to_string_lossy())));
    let has_allow_paths = o.contains_key("allow_paths");
    match o.get_mut("allow_paths").and_then(Value::as_array_mut) {
        Some(arr) => {
            for path in add {
                if !arr.contains(&path) {
                    arr.push(path);
                }
            }
        }
        // Not a list (or missing): a malformed one is left for the scope check to refuse.
        None if !has_allow_paths => {
            o.insert("allow_paths".into(), Value::Array(add));
        }
        None => {}
    }
}

/// The folders the MCP server of an agent of this `kind` is limited to (`--allow-path`). An agent
/// program has the machine already, under its own permissions, so its server gets no limit. The server
/// of a model behind an API gets the chat's working folder, so it can read back what the app saved
/// there for it (a screenshot, #34299); it runs for as long as the chat is connected, so the folders
/// configured in Preferences come with each request instead ([`add_chat_folders`]), and one taken
/// out is out of reach at once.
fn server_folders(kind: agents::Kind) -> Vec<std::path::PathBuf> {
    if kind.is_api() { vec![working_dir()] } else { Vec::new() }
}

/// The folders configured in Assistant preferences (#20326).
fn configured_allow_paths(paths: &[String]) -> Vec<std::path::PathBuf> {
    paths.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(std::path::PathBuf::from).collect()
}

/// Whether New chat would throw something away that the user may want (so it asks first).
pub fn new_chat_needs_confirm(app: &SolveApp) -> bool {
    app.agent_chat.new_chat_needs_confirm()
}

/// Take a queued message out of the queue.
pub fn remove_pending(app: &mut SolveApp, index: usize) {
    let chat = &mut app.agent_chat;
    if index < chat.pending.len() {
        chat.pending.remove(index);
        chat.chips_version += 1;
    }
    chat.pending_edit = None;
}

/// Drop waiting messages when every waiting message came from `assistant.send` for a design tab
/// that has since closed (and none is being edited in the window), so the queue never stays stuck
/// and no prompt ever runs on a different design.
pub(crate) fn drop_closed_control_pending(app: &mut SolveApp) -> bool {
    let all_closed_control = app.agent_chat.pending_edit.is_none()
        && !app.agent_chat.pending.is_empty()
        && app.agent_chat.pending.iter().all(|p| p.from_control && p.control_tab.is_some_and(|tab| app.docs.tab_index(tab).is_none()));
    if all_closed_control {
        app.agent_chat.pending.clear();
        app.agent_chat.stopped = false;
        true
    } else {
        false
    }
}

/// The turn ended: the queue goes on its own after a normal end, and after a Send now; not after
/// Stop, a sign-in request or an error. When every waiting message came from `assistant.send` and
/// its design has closed, drop them so the queue does not stay stuck and nothing runs on another
/// design. When a shared-session turn ended while the user was viewing another open tab
/// (`ended_on_other_tab`), keep pending follow-ups paused rather than running on that unrelated
/// tab.
fn after_turn(app: &mut SolveApp, ctx: &egui::Context, ended_on_other_tab: bool) {
    let reason = app.agent_chat.ended.take().unwrap_or_default();
    let steering = std::mem::take(&mut app.agent_chat.steering);
    if app.agent_chat.state() != State::Ready || app.agent_chat.pending.is_empty() {
        return;
    }
    if drop_closed_control_pending(app) {
        return;
    }
    if ended_on_other_tab {
        app.agent_chat.stopped = true;
        return;
    }
    if steering && !matches!(reason.as_str(), "auth" | "error") {
        send_queue(app, ctx, reason == "cancelled");
    } else if !app.agent_chat.stopped && reason.is_empty() {
        send_queue(app, ctx, false);
    }
}

/// A message whose text is the user's words, as tests send it.
#[cfg(test)]
fn start_turn(app: &mut SolveApp, text: String, image: bool, at: Option<usize>, files: Vec<attach::Attachment>) {
    start_turn_with(app, text.into(), image, at, files, None, None);
}

/// Start a message; `note` goes before the text for the agent, not into the conversation, and so
/// does what changed in the design since the agent's last turn ([`changed_note`]). The
/// files are named after the text (text files in full), and pictures go as images to an agent
/// that takes them. `at` is the message's place in the conversation, where its picture is kept.
/// `request` keeps the user's typed words for the design's notes when the prompt also has quotes or picks.
#[allow(clippy::too_many_arguments)]
fn start_turn_with(
    app: &mut SolveApp,
    prompt: Prompt,
    image: bool,
    at: Option<usize>,
    files: Vec<attach::Attachment>,
    request: Option<String>,
    note: Option<&str>,
) {
    if let Some(instructions) = crate::prefs::committed_agent_instructions(app).map(str::to_owned) {
        sync_chat_instructions(&mut app.agent_chat, &instructions);
    }
    let view_png = image.then(|| crate::control::view_png(app, VIEW_IMAGE.0, VIEW_IMAGE.1));
    let target_tab = Some(app.docs.active_tab());
    start_turn_with_on(&mut app.agent_chat, &app.session, target_tab, prompt, image, at, files, request, note, view_png);
}

fn sync_chat_instructions(chat: &mut AgentChat, instructions: &str) {
    if chat.backend.is_none() || chat.synced_instructions.as_deref() == Some(instructions) {
        return;
    }
    if let Some(b) = chat.backend.as_mut() {
        b.set_instructions(instructions);
    }
    chat.synced_instructions = Some(instructions.to_owned());
}

fn sync_all_instructions_with(app: &mut SolveApp, instructions: &str) {
    sync_chat_instructions(&mut app.agent_chat, instructions);
    for slot in app.docs.background_mut() {
        sync_chat_instructions(&mut slot.agent_chat, instructions);
    }
}

pub(super) fn sync_all_instructions(app: &mut SolveApp) {
    if let Some(instructions) = crate::prefs::committed_agent_instructions(app).map(str::to_owned) {
        sync_all_instructions_with(app, &instructions);
    }
}

#[allow(clippy::too_many_arguments)]
fn start_turn_with_on(
    chat: &mut AgentChat,
    session: &solidcraft_engine::Session,
    target_tab: Option<u64>,
    prompt: Prompt,
    image: bool,
    at: Option<usize>,
    files: Vec<attach::Attachment>,
    request: Option<String>,
    note: Option<&str>,
    view_png: Option<Result<Vec<u8>, String>>,
) {
    let text = context::with_context(session, &prompt.words, prompt.context.clone());
    let (pictures, documents) = (chat.images, chat.documents);
    let switched = chat
        .seen_design
        .as_deref()
        .filter(|(uid, _, _)| *uid != session.uid)
        .map(|(_, prev_name, _)| switched_design_note(prev_name, &session.doc.name, session.path.as_deref()));
    let changed = if switched.is_some() {
        switched
    } else {
        chat.seen.as_ref().and_then(Revision::get::<solidcraft_engine::doc::Document>).and_then(|seen| changed_note(&seen, &session.doc))
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        chat.awaiting_first_resumed_turn = false;
        if chat.running_kind.is_some_and(agents::Kind::is_api) {
            if !chat.running_id.is_empty() {
                chat.saved_session_agent_id = Some(chat.running_id.clone());
            }
            chat.saved_agent_base_url = (!chat.running_endpoint.is_empty()).then(|| chat.running_endpoint.clone());
            chat.persist_dirty = true;
        } else if chat.running_kind == Some(agents::Kind::Acp) && chat.saved_agent_base_url.take().is_some() {
            chat.persist_dirty = true;
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let resume_note: Option<String> = if std::mem::take(&mut chat.pending_resume_seed) {
        chat.check_stale_design = false;
        chat.persist_dirty = true;
        build_resume_context_note(&chat.items, at)
    } else if std::mem::take(&mut chat.check_stale_design) {
        let current_fp = design_fingerprint(&session.doc);
        (chat.saved_fingerprint.as_deref() != Some(current_fp.as_str())).then(|| STALE_DESIGN_NOTE.to_string())
    } else {
        None
    };
    #[cfg(target_arch = "wasm32")]
    let resume_note: Option<String> = None;
    // With the design's notes on, the agent is asked for its reason; its changes are listed anyway.
    let reason = session.doc.design_notes.record.then_some(NOTE_THE_REASON);
    let notes: Vec<&str> = resume_note.as_deref().into_iter().chain(note).chain(changed.as_deref()).chain(reason).collect();
    let lead = if notes.is_empty() { text.clone() } else { format!("{}\n\n{text}", notes.join("\n")) };
    // The whole message stays within the cap: the files' text gets what the words and the lines
    // naming files by their path leave.
    let by_path = attach::note(&files.iter().filter(|f| f.by_place()).cloned().collect::<Vec<_>>(), pictures, documents, 0);
    let budget = MAX_PROMPT.saturating_sub(lead.chars().count() + by_path.chars().count() + FILE_NAMES_ROOM);
    let about_files = attach::note(&files, pictures, documents, budget);
    let sent: String = format!("{lead}{about_files}").chars().take(MAX_PROMPT).collect();
    // What goes by path may be read by the agent's own read tools without asking (see
    // `on_permission`), once the message names it: a line cut off by the cap doesn't count.
    chat.send_by_path(&files, &sent);
    let mut parts = vec![PromptPart::Text(sent)];
    if image && let Some(rendered) = view_png {
        match rendered {
            Ok(png) => {
                parts.push(PromptPart::Image { mime: "image/png".into(), base64: backend::base64(&png) });
                chat.keep_picture(at, png);
            }
            Err(e) => log::warn!("the view's picture is left out of the prompt: {e}"),
        }
    }
    parts.extend(attach::parts(&files, pictures, documents));
    // The undo step is named after the message, or its first file when it has no words.
    let first_line = text.lines().find(|l| !l.trim().is_empty()).or_else(|| files.first().map(|f| f.name.as_str())).unwrap_or("");
    let label: String = first_line.chars().take(48).collect();
    let request = request.unwrap_or_else(|| typed_request(&text));
    chat.turn_warning = None;
    let now = crate::now_ms();
    chat.turn = Some(Turn {
        active: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        target_tab,
        start: Revision::of(&session.doc),
        start_undo: UndoMark::revision(&session.undo),
        feature_changes: (session.document_id.clone(), HashMap::new()),
        changes: 0,
        requests: 0,
        limit_told: false,
        refusals: HashMap::new(),
        label,
        tools_available: chat.tools_available.unwrap_or(chat.tools_port.is_some()),
        tool_called: false,
        replied: false,
        edit_requested: requests_edit(&text),
        request: request.clone(),
        made_features: HashSet::new(),
        call: None,
        made_params: HashSet::new(),
        made_notes: HashSet::new(),
        other_notes: HashSet::new(),
        began: now,
        heard: now,
        current_stage: None,
    });
    chat.last = Some((prompt, image, at, files, request));
    chat.unfinished = None;
    chat.state = Some(State::Busy);
    chat.stopped = false;
    chat.unread_done = false;
    chat.steering = false;
    chat.ended = None;
    if let Some(b) = chat.backend.as_mut() {
        b.prompt(&parts);
    }
}

/// What the user asked in `text` as typed in the message box, for the design's notes (#33142): its
/// quote pills left out (the agent gets the quoted passages written out, and the selection after the
/// words, which are not what was asked), trimmed and cut to what an entry keeps.
fn typed_request(text: &str) -> String {
    let typed = pills::quote_spans(text).iter().rev().fold(text.to_owned(), |t, span| pills::remove(&t, span.start, span.end));
    typed.trim().chars().take(solidcraft_engine::doc::design_notes::MAX_REQUEST_CHARS + 1).collect()
}

/// Add a file to the next message. A picture or text file is read and kept (see [`attach`]); a CAD
/// file is imported into the design at once, as its own component, and the message says so. To a
/// coding agent, any file or folder goes by its path instead ([`attach_by_path`]).
pub fn attach_path(app: &mut SolveApp, path: &str) -> std::result::Result<String, String> {
    if takes_paths(app) {
        return attach_by_path(app, path);
    }
    if app.agent_chat.files() >= attach::MAX_FILES {
        return Err(tr!("ui.agent_chat_files_max", max = &attach::MAX_FILES.to_string()));
    }
    let p = std::path::Path::new(path);
    let file = if attach::kind(p) == attach::Kind::Cad {
        if !p.is_file() {
            return Err(tr!("ui.agent_chat_file_not_a_file", name = path));
        }
        // Imported now, as a dropped file is; it joins the message once the import is in, so the
        // agent is told it was added only when it was. A full queue is refused at once.
        let name = attach::name_of(p);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut request = crate::file_load::Request::new(path, crate::file_load::Kind::Insert);
        request.reply = Some(tx);
        crate::file_load::begin_request(app, request).map_err(|e| tr!("ui.agent_chat_import_failed", name = &name, error = &e))?;
        return Ok(app.agent_chat.importing(name, rx));
    } else {
        // A picture is decoded and a PDF read off the window thread: a large one takes long enough
        // to stop it.
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(attach::kind(p), attach::Kind::Picture | attach::Kind::Pdf) {
            // A missing file is said at once; reading and decoding wait for the worker.
            if !p.is_file() {
                return Err(tr!("ui.agent_chat_file_not_a_file", name = &attach::name_of(p)));
            }
            let path = p.to_path_buf();
            return app.agent_chat.load(attach::name_of(p), move || attach::read(&path));
        }
        attach::read(p)?
    };
    Ok(app.agent_chat.add_file(file))
}

/// The conversation's agent reads files with tools of its own (a coding agent), so files and
/// folders go to it by their path. An endpoint has only SolidCraft's tools: it gets their contents.
fn takes_paths(app: &SolveApp) -> bool {
    agents::current(app).is_some_and(|e| !e.kind.is_api())
}

/// Add a file or folder for a coding agent: nothing of it is read or imported; the agent is told
/// where it is and reads it, whole and at full size, with its own tools.
fn attach_by_path(app: &mut SolveApp, path: &str) -> std::result::Result<String, String> {
    if app.agent_chat.files() >= attach::MAX_ON_MESSAGE {
        return Err(tr!("ui.agent_chat_files_max", max = &attach::MAX_ON_MESSAGE.to_string()));
    }
    let p = std::path::Path::new(path);
    let file = if p.is_dir() { attach::folder(p)? } else { attach::reference(p)? };
    Ok(app.agent_chat.add_file(file))
}

/// Add a picture from the clipboard (RGBA rows, as the system gives them) to the next message. It
/// goes with the message, to a coding agent too: there is no path to point it to.
pub fn attach_rgba(app: &mut SolveApp, width: usize, height: usize, rgba: &[u8]) -> std::result::Result<String, String> {
    let max = if takes_paths(app) { attach::MAX_ON_MESSAGE } else { attach::MAX_FILES };
    if app.agent_chat.files() >= max {
        return Err(tr!("ui.agent_chat_files_max", max = &max.to_string()));
    }
    if app.agent_chat.files_sent() >= attach::MAX_FILES {
        return Err(tr!("ui.agent_chat_paste_past_max", max = &attach::MAX_FILES.to_string()));
    }
    let n = app.agent_chat.pasted + 1;
    let name = format!("pasted picture {n}.png");
    app.agent_chat.pasted = n;
    // Encoded off the window thread, as a decoded picture is.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let rgba = rgba.to_vec();
        let named = name.clone();
        app.agent_chat.load(name, move || attach::from_rgba(named, width, height, &rgba))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let file = attach::from_rgba(name, width, height, rgba)?;
        Ok(app.agent_chat.add_file(file))
    }
}

/// Attach the picture on the clipboard, if it holds one.
#[cfg(not(target_arch = "wasm32"))]
pub fn paste_picture(app: &mut SolveApp) -> std::result::Result<String, String> {
    let image = arboard::Clipboard::new().and_then(|mut c| c.get_image()).map_err(|_| tr!("ui.agent_chat_no_picture").to_string())?;
    attach_rgba(app, image.width, image.height, &image.bytes)
}

/// Files dropped on the chat attach to the next message; called before the app handles drops, so
/// those taken aren't opened too. A drop is the chat's when the pointer was last seen over it:
/// the platform gives no position during a drag (winit 0.30), so that is the best the chat can
/// know; the + button always works.
pub fn take_drops(app: &mut SolveApp, ctx: &egui::Context) {
    if !drop_is_ours(&app.agent_chat, ctx) || !ctx.input(|i| !i.raw.dropped_files.is_empty()) {
        return;
    }
    let files = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
    attach_dropped(app, files.iter().map(|f| f.path().to_path_buf()));
}

/// Whether files dropped now would be the chat's: the pointer was last seen over it.
pub(crate) fn drop_is_ours(chat: &AgentChat, ctx: &egui::Context) -> bool {
    let Some(rect) = chat.drop_rect else { return false };

    ctx.input(|i| i.pointer.latest_pos()).is_some_and(|p| rect.contains(p))
}

/// Attach dropped files; a refused one says why in the conversation.
pub(crate) fn attach_dropped(app: &mut SolveApp, paths: impl Iterator<Item = std::path::PathBuf>) {
    for p in paths {
        if p.as_os_str().is_empty() {
            continue;
        }
        if let Err(e) = attach_path(app, &p.to_string_lossy()) {
            app.agent_chat.notice(e, true);
        }
    }
}

/// Stop: ask the agent to stop the message it is on; requests waiting for approval are declined.
/// Messages queued meanwhile stay queued (they wait for Send).
pub fn cancel(app: &mut SolveApp) {
    crate::edit_in_place::forget_after_turn(app);
    cancel_reviewed_edits(app);
    cancel_on(&mut app.agent_chat);
}

fn cancel_on(chat: &mut AgentChat) {
    chat.steering = false;
    chat.stopped = true;
    interrupt_on(chat);
}

/// Ask the agent to stop the message it is on and decline what waits for approval.
fn interrupt(app: &mut SolveApp) {
    cancel_reviewed_edits(app);
    interrupt_on(&mut app.agent_chat);
}

fn interrupt_on(chat: &mut AgentChat) {
    decline_all_on(chat, "the user stopped the message");
    if let Some(b) = chat.backend.as_mut() {
        b.cancel();
    }
    retire_permission_cards(chat);
}

/// The agent's own questions still unanswered when their message ends or stops can't be
/// answered any more (a plan in one of them stays unapproved).
fn retire_permission_cards(chat: &mut AgentChat) {
    for i in &mut chat.items {
        if let Item::Permission { answer: a @ None, .. } = i {
            *a = Some(tr!("ui.agent_chat_cancel").to_string());
        }
    }
}

fn decline_all(app: &mut SolveApp, why: &str) {
    decline_all_on(&mut app.agent_chat, why);
}

fn decline_all_on(chat: &mut AgentChat, why: &str) {
    let held = std::mem::take(&mut chat.held);
    for h in held {
        for item in &mut chat.items {
            if let Item::Approval { id: x, answer, .. } = item
                && *x == h.id
            {
                *answer = Some(false);
            }
        }
        let _ = h.req.reply.send(json!({"ok": false, "error": format!("{} {why}", solidcraft_control::NOT_RUN)}));
    }
}

/// Allow or deny a held request.
pub fn approve(app: &mut SolveApp, id: u64, allow: bool) {
    // Held before the agent went into plan mode: allowing it now would change the design.
    if allow && app.agent_chat.plans_only() {
        app.agent_chat.gate_refused(PLAN_MODE_REFUSAL);
        approve_with(app, id, false, PLAN_MODE_REFUSAL);
        return;
    }
    if allow && app.agent_chat.held.iter().any(|held| held.id == id && held.review.is_some()) {
        apply_hole_review(app, id);
        return;
    }
    approve_with(app, id, allow, "the user declined this call");
}

/// Allow a held request and remember to allow its tool for this agent from now on.
pub fn approve_always(app: &mut SolveApp, id: u64) {
    if app.agent_chat.held.iter().any(|held| held.id == id && held.review.is_some()) {
        return;
    }
    let tool = app.agent_chat.items.iter().find_map(|i| match i {
        Item::Approval { id: x, tool, .. } if *x == id => Some(tool.clone()),
        _ => None,
    });
    if let Some(tool) = tool {
        let agent = app.agent_chat.running_id.clone();
        // A batch's card holds one line per command that asked: each is remembered on its own.
        for key in tool.lines().filter(|k| !k.is_empty()) {
            agents::remember(&mut app.preferences, &agent, key);
        }
    }
    approve(app, id, true);
}

/// Answer the agent's own permission question at `index` with one of its options (`None`:
/// cancelled); an "always allow" answer is remembered for this agent and tool.
pub fn answer_permission(app: &mut SolveApp, index: usize, option: Option<&str>) {
    if let (Some(o), Some(Item::Permission { title, options, answer: None, .. })) = (option, app.agent_chat.items.get(index))
        && options.iter().any(|x| x.id == o && x.kind == "allow_always")
    {
        let (agent, title) = (app.agent_chat.running_id.clone(), title.clone());
        agents::remember(&mut app.preferences, &agent, &title);
    }
    app.agent_chat.answer(index, option);
}

/// The agent asks before running something of its own. The chat's own MCP tools are checked by
/// SolidCraft's gate, so they're allowed here (no double question, see [`acp::is_bridge_tool`]);
/// so is a read of a file or folder the user attached by path in this conversation or (when
/// `ai_permissions` is not locked by organization policy) explicitly configured in
/// Preferences → Assistant → Allowed Folders (`reads`, see [`acp::read_path`]), and
/// Claude Code writing its plan in its plan folder (`writes`, see [`is_plan_file`]) or reading it
/// back, and Claude Code reading back a tool result it saved because it was too long to return
/// whole ([`acp::is_tool_result`]). Claude Code's read and write tools are on only for these: any
/// other read or write of Claude Code's is declined without asking, whatever the mode or a remembered answer. A question
/// is Claude Code's when its adapter names one of those tools (`claude_tool`, [`acp::ClaudeCalls`]),
/// whatever command started it, or when the agent is that adapter. A question that brings a plan
/// to approve always goes to the user. Otherwise the mode or an earlier "always allow" may answer;
/// otherwise the user is asked. An automatic answer leaves nothing in the chat (only a debug log
/// line).
fn on_permission(app: &mut SolveApp, question: Question) {
    let claude = runs_claude_code(app);
    on_permission_on(&mut app.agent_chat, question, &app.preferences, &app.policy, claude);
}

/// The path, resolved through links, lies in one of the folders explicitly listed in
/// Preferences → Assistant → Allowed Folders (`agent_allowed_paths`): a link inside an allowed
/// folder that leads out of it does not count.
fn in_allowed_folders(path: &std::path::Path, allowed: &[String]) -> bool {
    let Ok(real) = std::fs::canonicalize(path) else { return false };
    configured_allow_paths(allowed)
        .into_iter()
        .filter_map(|root| std::fs::canonicalize(root).ok())
        .filter(|root| root.is_dir())
        .any(|root| real.starts_with(&root))
}

fn on_permission_on(chat: &mut AgentChat, question: Question, preferences: &crate::prefs::Prefs, policy: &crate::policy::Policy, claude: bool) {
    let Question { key, title, kind, options, reads, writes, plan, claude_tool } = question;
    let agent = chat.running_id.clone();
    let locked = policy.locks("ai_permissions");
    let attached = reads.as_deref().is_some_and(|path| chat.attached_by_path(path));
    let allowed_folder = !locked && !attached && reads.as_deref().is_some_and(|path| in_allowed_folders(path, &preferences.agent_allowed_paths));
    // Only Claude Code's plan is its own to write and read back; another agent's follow the mode.
    let plans = chat.plans.as_deref().filter(|_| claude);
    let plan_file = writes.as_deref().zip(plans).is_some_and(|(path, plans)| is_plan_file(plans, path));
    let plan_read = writes.is_none() && reads.as_deref().zip(plans).is_some_and(|(path, plans)| is_plan_file(plans, path));
    // Only Claude Code saves a long tool result to read back; it is the agent's own output.
    let results = chat.results.as_deref().filter(|_| claude);
    let result_read = writes.is_none() && reads.as_deref().zip(results).is_some_and(|(path, project)| acp::is_tool_result(project, path));
    let named = |tools: &[&str]| claude_tool.as_deref().is_some_and(|tool| tools.contains(&tool));
    let claude_read = named(acp::CLAUDE_ASK_TOOLS)
        || (matches!(kind.as_deref(), Some("read" | "search")) && !acp::is_bridge_tool(&title, kind.as_deref()) && claude);
    if !attached && !allowed_folder && !plan_read && !result_read && claude_read {
        let reject = options.iter().find(|o| o.kind == "reject_once").or_else(|| options.iter().find(|o| o.kind.starts_with("reject")));
        if let Some(b) = chat.backend.as_mut() {
            b.answer_permission(key, reject.map(|o| o.id.as_str()));
        }
        chat.push(Item::Notice { text: tr!("ui.ai_declined_read", title = &title), error: false });
        return;
    }
    if !plan_file && (named(acp::CLAUDE_PLAN_TOOLS) || (writes.is_some() && claude)) {
        let decline = options.iter().find(|o| o.kind == "reject_once").map(|o| o.id.clone());
        if let Some(b) = chat.backend.as_mut() {
            b.answer_permission(key, decline.as_deref());
        }
        chat.push(Item::Notice { text: tr!("ui.ai_declined_write", title = &title), error: false });
        return;
    }
    let mode = if locked { preferences.ai_permissions } else { agents::mode_for(preferences, &agent) };
    let remembered = !locked && agents::always_allowed(preferences, &agent, &title);
    let why = if plan.is_some() {
        // A plan to approve is always the user's to read and answer.
        None
    } else if acp::is_bridge_tool(&title, kind.as_deref()) {
        Some("SolidCraft's own tool")
    } else if attached {
        Some("attached by path")
    } else if allowed_folder {
        Some("in allowed folder")
    } else if plan_read {
        Some("plan read back")
    } else if result_read {
        Some("tool result read back")
    } else if plan_file {
        Some("plan file")
    } else if remembered {
        Some("remembered answer")
    } else if mode == agents::Mode::All {
        Some("mode Allow everything")
    } else {
        None
    };
    let once = options.iter().find(|o| o.kind == "allow_once");
    let always = options.iter().find(|o| o.kind == "allow_always");
    let pick = if remembered { always.or(once) } else { once.or(always) }.map(|o| o.id.clone());
    match (why, pick) {
        (Some(why), Some(option)) => {
            if let Some(b) = chat.backend.as_mut() {
                b.answer_permission(key, Some(&option));
            }
            // Nothing for the user to do, so nothing in the chat; the log keeps it.
            log::debug!("agent chat: auto-allowed {title} ({why})");
        }
        _ => chat.push(Item::Permission { key, title, options, answer: None, plan }),
    }
}

/// The running agent is Claude Code's ACP adapter: its backend recognised it when it started, or
/// its command says so now.
fn runs_claude_code(app: &SolveApp) -> bool {
    let entries = agents::entries(app);
    runs_claude_code_on(&app.agent_chat, &entries)
}

fn runs_claude_code_on(chat: &AgentChat, entries: &[agents::Entry]) -> bool {
    let running = &chat.running_id;
    chat.backend.as_ref().is_some_and(|b| b.claude_code()) || entries.iter().any(|entry| &entry.id == running && acp::is_claude_adapter(&entry.argv))
}

/// `path` is a plan file in the plan folder `plans`: an absolute path to a Markdown file right in
/// it, never a link. A path through a link to the folder still counts; the folder must exist.
fn is_plan_file(plans: &std::path::Path, path: &std::path::Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let (Ok(plans), Some(folder), Some(name)) = (std::fs::canonicalize(plans), path.parent(), path.file_name()) else { return false };
    let markdown = std::path::Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("md"));
    let in_folder = std::fs::canonicalize(folder).is_ok_and(|folder| folder == plans);
    // A plan being revised must be a file really in the folder; a new one must not be there yet.
    // A link, even one to nothing, is neither: where it leads can't be checked.
    let stays = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.is_file() && std::fs::canonicalize(path).is_ok_and(|real| real.parent() == Some(plans.as_path())),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    markdown && in_folder && stays
}

/// How long a plan file is kept after its last change: long enough for any conversation still going.
const PLAN_KEPT: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

/// Make Claude Code's plan folder, and delete the plans in it not changed for [`PLAN_KEPT`]: every
/// plan Claude Code writes stays there, and nothing else reads them once the conversation is over.
#[cfg(not(target_arch = "wasm32"))]
fn tidy_plans(plans: &std::path::Path, now: std::time::SystemTime) {
    let _ = std::fs::create_dir_all(plans);
    let Ok(entries) = std::fs::read_dir(plans) else { return };
    for entry in entries.flatten() {
        // The entry's own metadata: a link is not a file here, so it stays, and what it leads to too.
        let old = entry
            .metadata()
            .ok()
            .filter(std::fs::Metadata::is_file)
            .and_then(|m| m.modified().ok())
            .and_then(|changed| now.duration_since(changed).ok())
            .is_some_and(|age| age > PLAN_KEPT);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn requires_foreground_in_shared_session(req: &ControlRequest) -> bool {
    if !matches!(req.method.as_str(), "engine.execute" | "command") {
        return false;
    }
    let Some(cmd) = req.params.get("command").or(req.params.get("id")).and_then(Value::as_str) else {
        return false;
    };
    let id = solidcraft_engine::find_command(cmd).map_or(cmd, |spec| spec.id);
    match id {
        "document.activate" | "view.next_tab" | "view.previous_tab" | "doc.open" | "file.import" => true,
        "file.new" => req.params.get("params").and_then(|p| p.get("new_tab")).and_then(Value::as_bool) == Some(true),
        _ => false,
    }
}

/// A request that names its `document` runs on that design, not on the turn's tab.
fn names_document(req: &ControlRequest) -> bool {
    req.params.get("document").is_some_and(|v| !v.is_null())
}

fn approve_with(app: &mut SolveApp, id: u64, allow: bool, why: &str) {
    if let Some(tab) = app.agent_chat.target_tab().filter(|tab| *tab != app.docs.current_tab()) {
        // The same queues `pump_tools_for` gives a request that needs no approval.
        let req = app.agent_chat.held.iter().find(|h| h.id == id).map(|h| &h.req);
        let by_document = req.is_some_and(names_document);
        let fg = req.is_some_and(requires_foreground_in_shared_session);
        let SolveApp { agent_chat, docs, control_held, chat_jobs, .. } = app;
        if by_document {
            approve_with_on(agent_chat, &mut chat_jobs.held, id, allow, why);
            return;
        }
        if fg {
            approve_with_on(agent_chat, control_held, id, allow, why);
            return;
        }
        if let Some(slot) = docs.slot_for_tab_mut(tab) {
            approve_with_on(agent_chat, &mut slot.jobs.chat_jobs.held, id, allow, why);
            return;
        }
    }
    approve_with_on(&mut app.agent_chat, &mut app.chat_jobs.held, id, allow, why);
}

fn approve_with_on(chat: &mut AgentChat, out_held: &mut std::collections::VecDeque<ControlRequest>, id: u64, allow: bool, why: &str) {
    let Some(i) = chat.held.iter().position(|h| h.id == id) else { return };
    let h = chat.held.remove(i);
    for item in &mut chat.items {
        if let Item::Approval { id: x, answer, .. } = item
            && *x == id
        {
            *answer = Some(allow);
        }
    }
    if allow {
        out_held.push_back(h.req);
    } else {
        let _ = h.req.reply.send(json!({"ok": false, "error": format!("{} {why}", solidcraft_control::NOT_RUN)}));
    }
}

/// Recognise only explicit English edit requests; informational questions stay quiet.
/// This checks the user's opening words, never interprets the model's prose as a call.
fn requests_edit(text: &str) -> bool {
    let opening: String = text.trim().chars().take(160).collect::<String>().to_ascii_lowercase();
    let mut words = opening.as_str();
    for prefix in ["please ", "can you ", "could you ", "would you ", "please "] {
        if let Some(rest) = words.strip_prefix(prefix) {
            words = rest;
        }
    }
    [
        "add", "create", "make", "change", "rename", "move", "rotate", "delete", "remove", "sketch", "extrude", "round", "fillet", "chamfer",
        "scale", "cut", "drill",
    ]
    .iter()
    .any(|verb| words.strip_prefix(*verb).is_some_and(|rest| rest.starts_with(char::is_whitespace)))
}

/// The message is answered: its changes become one undo step, and what still waits is declined.
fn end_turn(app: &mut SolveApp) {
    if let Some(tab) = app.agent_chat.target_tab().filter(|tab| *tab != app.docs.current_tab())
        && let Some(slot) = app.docs.slot_for_tab_mut(tab)
    {
        end_turn_on(&mut app.agent_chat, &mut slot.session);
        return;
    }
    end_turn_on(&mut app.agent_chat, &mut app.session);
}

fn end_turn_on(chat: &mut AgentChat, session: &mut solidcraft_engine::Session) {
    decline_all_on(chat, "the message ended");
    retire_permission_cards(chat);
    finish_turn(chat, session);
}

fn finish_turn(chat: &mut AgentChat, session: &mut solidcraft_engine::Session) {
    let Some(turn) = chat.turn.take() else { return };
    turn.active.store(false, std::sync::atomic::Ordering::Relaxed);
    let steps = merge_turn(&mut session.undo, &turn);
    record_design_note(&chat.agent, session, &turn);
    // A turn the agent never answered (a sign-in, an error before its reply) showed it nothing.
    if turn.replied || turn.tool_called || turn.requests > 0 {
        chat.seen = Some(Revision::of(&session.doc));
        chat.seen_design = Some(Box::new((session.uid, session.doc.name.clone(), session.path.clone())));
        #[cfg(not(target_arch = "wasm32"))]
        {
            chat.saved_fingerprint = Some(design_fingerprint(&session.doc));
            chat.persist_dirty = true;
        }
    }
    if chat.ended.as_deref() == Some("")
        && !chat.stopped
        && turn.tools_available
        && !turn.tool_called
        && turn.requests == 0
        && turn.changes == 0
        && steps == 0
        && turn.start.is(&session.doc)
        && (!turn.replied || turn.edit_requested)
    {
        let warning = tr!("ui.agent_chat_no_tool_call").to_string();
        chat.turn_warning = Some(warning.clone());
        chat.notice(warning, false);
    }
    if let Some(c) = &turn.call {
        chat.leave_behind(c.clone());
    }
    // Stopped in the middle of a script or batch that did not go back: say that its steps stay.
    if let Some(c) = turn.call.as_ref().filter(|c| c.steps > 0 && (chat.stopped || chat.steering)) {
        let text = if c.changed_meanwhile { tr!("ui.agent_chat_stopped_kept_changed") } else { tr!("ui.agent_chat_stopped_kept") };
        chat.notice(text.to_string(), false);
    }
    if steps > 0 {
        chat.push(change_item(session, &turn, steps));
    }
    // How long the answer took, under its last item ("Answered in 23 min").
    let answered = chat.ended.as_deref().is_some_and(|r| !matches!(r, "cancelled" | "error" | "auth")) && !chat.stopped;
    let took = (crate::now_ms() - turn.began).max(0.0);
    if chat.times.len() == chat.items.len()
        && let Some(stamp) = chat.times.last_mut()
    {
        stamp.took = Some((took, answered));
    }
}

/// With the design's notes on (`design_notes.record`, #33142), keep one entry for a turn whose
/// agent changed features or parameters: when it ended, the agent, the request and what changed
/// from the turn's start to now, by id, of what the agent's own requests changed (an edit the user
/// made by hand meanwhile is left out unless the agent changed the same thing).
///
/// What the agent wrote with `design_notes.add` during the turn is the entry's reason: the two are
/// one entry. With the notes off, an agent the user asked for a note still leaves it, with its name
/// and without the request and the changes, which only the switch records.
///
/// The entry is added after the turn's steps, with no step of its own. When they were merged into
/// one, that step's design is the one from before the turn, so undoing it takes the entry away too.
/// When they were not (the turn changed the model and a drawing, whose steps undo in their own
/// part), undoing any of the turn's model steps brings back a design saved before the entry, so the
/// entry goes with the first of them; undoing a drawing step keeps it, and an entry lists no drawing
/// changes. An entry never stays to describe model changes that were undone.
fn record_design_note(agent: &str, session: &mut solidcraft_engine::Session, turn: &Turn) {
    use solidcraft_engine::doc::design_notes::DesignNote;
    let record = session.doc.design_notes.record;
    let changed = record && !(turn.made_features.is_empty() && turn.made_params.is_empty());
    // (a note the agent wrote and deleted again, or the user deleted meanwhile, stays deleted)
    let wrote: HashSet<u64> = session.doc.design_notes.entries.iter().filter(|e| turn.made_notes.contains(&(e.id, e.at))).map(|e| e.id).collect();
    if !changed && wrote.is_empty() {
        return;
    }
    let mut note = DesignNote::default();
    if record {
        let Some(before) = turn.start.get::<solidcraft_engine::doc::Document>() else { return };
        note = DesignNote::changes(&before, &session.doc).only(&turn.made_features, &turn.made_params);
        note.request = turn.request.clone();
    }
    note.at = crate::now_ms().max(0.0) as u64;
    note.agent = agent.to_owned();
    if !wrote.is_empty() || note.has_changes() {
        session.doc_mut().design_notes.finish_turn(&wrote, note);
    }
}

/// The row that deletes the design's `count` saved notes, as the panel's menu shows it.
pub(crate) fn delete_notes_label(count: usize) -> String {
    tr!("ui.agent_chat_delete_notes", count = &count.to_string())
}

/// Delete the notes the open design keeps (`design_notes.clear`: one undo step, so nothing is asked
/// first), and say that its file holds them until it is saved.
pub(crate) fn delete_saved_notes(app: &mut SolveApp) {
    match app.run("design_notes.clear", json!({})) {
        Ok(_) => app.set_localized_status(tr!("ui.agent_chat_notes_deleted").to_string(), false),
        Err(e) => app.agent_chat.notice(e, true),
    }
}

/// The design's notes dated `began` (ms) or later, by id and time, as it is and in the steps Undo
/// and Redo go to: a note the user wrote and deleted since the agent's last request is only there.
fn notes_since(session: &solidcraft_engine::Session, began: f64) -> Vec<(u64, u64)> {
    let since = began.max(0.0) as u64;
    let steps = session.undo.iter().chain(&session.redo).map(|step| &step.doc);
    let notes = steps.chain([&session.doc]).flat_map(|doc| &doc.design_notes.entries);
    notes.map(|e| (e.id, e.at)).filter(|note| note.1 >= since).collect()
}

/// Collect only the features written by this request. Human edits that happened while the
/// command computed are already part of `before`, taken on the window thread at commit time;
/// `notes` are those of the design and its history then ([`notes_since`]).
fn record_feature_changes(
    turn: &mut Turn,
    document: &str,
    before_doc: &solidcraft_engine::doc::Document,
    after: &solidcraft_engine::doc::Document,
    notes: &[(u64, u64)],
) {
    let (recorded_document, features) = &mut turn.feature_changes;
    if recorded_document != document {
        recorded_document.clear();
        recorded_document.push_str(document);
        features.clear();
        turn.made_features.clear();
        turn.made_params.clear();
        turn.made_notes.clear();
        turn.other_notes.clear();
    }
    let before: HashMap<_, _> = before_doc.features.iter().map(|feature| (feature.id, feature)).collect();
    let present: HashSet<_> = after.features.iter().map(|feature| feature.id).collect();
    features.retain(|id, _| present.contains(id));
    for feature in &after.features {
        if before.get(&feature.id).is_none_or(|old| *old != feature) {
            features.insert(feature.id, feature.clone());
            turn.made_features.insert(feature.id);
        }
    }
    // For the design's notes: the features it deleted too, and the user parameters it changed.
    turn.made_features.extend(before.keys().filter(|id| !present.contains(*id)));
    let made = solidcraft_engine::doc::design_notes::parameter_changes(before_doc, after);
    turn.made_params.extend(made.into_iter().map(|p| p.name));
    // The notes it wrote: new ones dated in this turn (in whole milliseconds). One that was there
    // before a request of the agent's, and that it had not written, is someone else's, also when
    // Undo brings it back; so is an older one.
    let had = before_doc.design_notes.entries.iter().map(|e| (e.id, e.at)).chain(notes.iter().copied());
    turn.other_notes.extend(had.filter(|note| !turn.made_notes.contains(note)));
    let since = turn.began.max(0.0) as u64;
    let new = after.design_notes.entries.iter().map(|e| (e.id, e.at)).filter(|note| note.1 >= since && !turn.other_notes.contains(note));
    turn.made_notes.extend(new);
}

/// The card's model targets are still present and evaluated at the end of the message.
fn change_item(session: &solidcraft_engine::Session, turn: &Turn, steps: usize) -> Item {
    let (document, changed) = &turn.feature_changes;
    let mut features = Vec::new();
    if document == &session.document_id && !changed.is_empty() {
        let start = turn.start.get::<solidcraft_engine::doc::Document>();
        let before: HashMap<_, _> = start.iter().flat_map(|doc| &doc.features).map(|feature| (feature.id, feature)).collect();
        let evaluated: HashSet<_> = session
            .model
            .results
            .iter()
            .filter(|result| !result.skipped && !result.stale && result.error.is_none())
            .map(|result| result.id)
            .collect();
        features.extend(session.doc.features.iter().filter_map(|feature| {
            (changed.get(&feature.id) == Some(feature)
                && evaluated.contains(&feature.id)
                && before.get(&feature.id).is_none_or(|old| *old != feature))
            .then_some(feature.id)
        }));
    }
    Item::Changes {
        steps,
        summary: turn_summary(turn, &session.doc),
        features,
        revision: Revision::of(&session.doc),
        history: UndoMark::revision(&session.undo),
        undone: false,
    }
}

/// [`merge_undo`] of `turn`'s steps: the design and history it began on come back from its
/// revisions.
fn merge_turn(undo: &mut Vec<solidcraft_engine::Snapshot>, turn: &Turn) -> usize {
    let (Some(start_doc), Some(start)) = (turn.start.get::<solidcraft_engine::doc::Document>(), turn.start_undo.get::<UndoMark>()) else {
        return 0;
    };
    merge_undo(undo, &start_doc, &start, &tr!("ui.agent_chat_undo_label", message = &turn.label))
}

/// Undo a message's changes from the conversation (only while they are the last thing done).
pub fn undo_changes(app: &mut SolveApp, index: usize) {
    let Some(Item::Changes { revision, history, undone, .. }) = app.agent_chat.items.get(index) else { return };
    if *undone || !revision.is(&app.session.doc) || !UndoMark::reached(history, &app.session.undo) {
        return;
    }
    // (this step, not a command that waits for a weld's bead)
    if app.run_now("edit.undo", json!({})).is_ok()
        && let Some(Item::Changes { undone, .. }) = app.agent_chat.items.get_mut(index)
    {
        *undone = true;
        app.agent_chat.model_changes_shown = None;
    }
}

/// The pending proposal's native command, if it still belongs to the design being shown.
pub(crate) fn hole_review_commands(app: &mut SolveApp) -> Option<Vec<(String, Value)>> {
    let review = app.agent_chat.held.iter().find_map(|held| held.review.as_ref())?;
    if !matches_review_document(&mut app.session, &review.document) {
        return None;
    }
    Some(vec![("solid.hole".into(), review.params()?)])
}

fn matches_review_document(session: &mut solidcraft_engine::Session, guard: &solidcraft_control::DesignGuard) -> bool {
    guard.document_id == session.document_id && guard.session_revision == session.revision && guard.design_revision == session.design_revision()
}

pub(crate) fn refuse_stale_review(session: &mut solidcraft_engine::Session, request: &ControlRequest) -> bool {
    let Some(guard) = &request.design_guard else { return false };
    if matches_review_document(session, guard) {
        return false;
    }
    request.ticket.cancel();
    let _ = request.reply.send(json!({
        "ok": false,
        "error": format!("{} the design changed after the edit was reviewed", solidcraft_control::NOT_RUN)
    }));
    true
}

fn cancel_reviewed_edits(app: &SolveApp) {
    for request in app.control_held.iter().chain(&app.chat_jobs.held).filter(|request| request.design_guard.is_some()) {
        request.ticket.cancel();
    }
    for job in app.control_job.iter().chain(&app.chat_jobs.job) {
        job.cancel_reviewed_edit();
    }
}

/// Review belongs to the visible design even when its Assistant turn can continue in the background.
pub(crate) fn leave_hole_review(app: &mut SolveApp) {
    if let Some(id) = app.agent_chat.held.iter().find(|held| held.review.is_some()).map(|held| held.id) {
        approve_with(app, id, false, "the design tab was left before the Hole proposal was applied");
    }
    cancel_reviewed_edits(app);
}

fn hole_review_state(app: &mut SolveApp) -> Option<Result<bool, String>> {
    app.agent_chat.held.iter().find_map(|held| held.review.as_ref())?;
    let Some(commands) = hole_review_commands(app) else { return Some(Err(tr("ui.agent_hole_review_invalid").to_owned())) };
    Some(crate::preview::hole_review_state(app, &commands))
}

fn apply_hole_review(app: &mut SolveApp, id: u64) {
    if !matches!(hole_review_state(app), Some(Ok(true))) {
        return;
    }
    let limit = app.preferences.agent_chat_turn_limit;
    let Some(turn) = app.agent_chat.turn.as_mut() else { return };
    if limit > 0 && turn.changes >= limit.clamp(1, 1000) {
        approve_with(app, id, false, "this message reached its limit on design changes");
        return;
    }
    let Some(held) = app.agent_chat.held.iter_mut().find(|held| held.id == id) else { return };
    let Some(review) = held.review.as_ref() else { return };
    let Some(params) = review.params() else { return };
    held.req.design_guard = Some(review.document.clone());
    held.req.params["command"] = json!("solid.hole");
    if let Some(request) = held.req.params.as_object_mut() {
        request.remove("id");
    }
    held.req.params["params"] = params;
    // The person has just reviewed the cut in the viewport. Dispatch it directly so
    // the cursor does not replay the operation or replace the trusted request.
    held.req.params["animate"] = json!(false);
    turn.changes += 1;
    approve_with(app, id, true, "");
}

fn hold_hole_review(chat: &mut AgentChat, session: &mut solidcraft_engine::Session, req: ControlRequest, foreground: bool) {
    let result = if !foreground {
        Err("show the design's Model view before asking to review a Hole proposal".into())
    } else if chat.stopped || chat.steering || req.ticket.is_cancelled() {
        Err("the message or the request was stopped".into())
    } else if chat.held.iter().any(|held| held.review.is_some()) {
        Err("another Hole proposal is already waiting for review".into())
    } else {
        hole_review::Review::new(session, &req.params["params"])
    };
    match result {
        Ok(review) => {
            chat.next_approval += 1;
            let id = chat.next_approval;
            let tool = HOLE_REVIEW_COMMAND.to_owned();
            chat.push(Item::Approval { id, title: tr("ui.agent_hole_review_title").to_owned(), tool, answer: None });
            chat.held.push(Held { id, req, since: crate::now_ms(), review: Some(review) });
        }
        Err(error) => {
            let _ = req.reply.send(json!({"ok": false, "error": format!("{} {error}", solidcraft_control::NOT_RUN)}));
        }
    }
}

fn model_changes_view_visible(app: &SolveApp) -> bool {
    !app.home.open
        && app.docs.views.active().kind == solidcraft_views::ViewKind::Model
        && !crate::drawing_workspace::active(app)
        && !crate::render_workspace::active(app)
}

fn current_model_changes(app: &SolveApp, index: usize) -> Option<&[u64]> {
    if !model_changes_view_visible(app) {
        return None;
    }
    let Item::Changes { features, revision, history, undone: false, .. } = app.agent_chat.items.get(index)? else { return None };
    (!features.is_empty() && revision.is(&app.session.doc) && UndoMark::reached(history, &app.session.undo)).then_some(features)
}

fn active_model_changes(app: &SolveApp) -> Option<(usize, &[u64])> {
    let (index, revision) = app.agent_chat.model_changes_shown.as_ref()?;
    if shown(app) && app.agent_chat.open && *revision == app.session.design_token() {
        return Some((*index, current_model_changes(app, *index)?));
    }
    None
}

pub(crate) fn model_changes_index(app: &SolveApp) -> Option<usize> {
    active_model_changes(app).map(|(index, _)| index)
}

pub(crate) fn model_changes_targets(app: &SolveApp) -> impl Iterator<Item = solidcraft_engine::Sel> + '_ {
    active_model_changes(app).map(|(_, features)| features).into_iter().flatten().map(|&id| solidcraft_engine::Sel::Feature { id })
}

fn toggle_model_changes(app: &mut SolveApp, index: usize) {
    app.agent_chat.model_changes_shown = if model_changes_index(app) != Some(index) && current_model_changes(app, index).is_some() {
        Some((index, app.session.design_token()))
    } else {
        None
    };
}

/// The requests the agent's tools sent through the chat's endpoint: each one passes the gate.
fn pump_tools(app: &mut SolveApp) {
    if let Some(tab) = app.agent_chat.target_tab().filter(|tab| *tab != app.docs.current_tab()) {
        let SolveApp { session: shown, agent_chat, docs, preferences, policy, control_held, chat_jobs, .. } = app;
        let shown_unsaved = has_unsaved_changes(shown);
        if let Some(slot) = docs.slot_for_tab_mut(tab) {
            pump_tools_for(
                agent_chat,
                &mut slot.session,
                preferences,
                policy,
                &mut slot.jobs.chat_jobs.held,
                Some(control_held),
                Some(&mut chat_jobs.held),
                false,
                Some(shown_unsaved),
            );
        }
        return;
    }
    pump_tools_for(&mut app.agent_chat, &mut app.session, &app.preferences, &app.policy, &mut app.chat_jobs.held, None, None, true, None);
}

/// Whether putting another design in place of `session`'s loses work. An import not changed
/// since it was opened is all in its file.
fn has_unsaved_changes(session: &solidcraft_engine::Session) -> bool {
    session.is_dirty() && !session.unchanged_import()
}

#[allow(clippy::too_many_arguments)]
fn pump_tools_for(
    chat: &mut AgentChat,
    session: &mut solidcraft_engine::Session,
    preferences: &crate::prefs::Prefs,
    policy: &crate::policy::Policy,
    out_held: &mut std::collections::VecDeque<ControlRequest>,
    mut foreground_held: Option<&mut std::collections::VecDeque<ControlRequest>>,
    mut document_routed_held: Option<&mut std::collections::VecDeque<ControlRequest>>,
    foreground: bool,
    // `None` while `session` is the design shown; else whether the one shown has unsaved changes.
    shown_unsaved: Option<bool>,
) {
    let Some(rx) = chat.tools_rx.take() else { return };
    let configured = preferences.agent_chat_turn_limit;
    let limit = if configured == 0 { u32::MAX } else { configured.clamp(1, 1000) };
    // The organization's permissions, when its policy sets them (see `agents::mode_in_force`).
    let policy_mode = policy.locks("ai_permissions").then_some(preferences.ai_permissions);
    for mut req in rx.try_iter().take(64) {
        if req.method == "mcp.options" {
            let _ = req.reply.send(json!({"ok": true, "result": {"compact": preferences.mcp_compact, "in_app_assistant": true}}));
            continue;
        }
        let refuse = |req: ControlRequest, e: String| {
            let _ = req.reply.send(json!({"ok": false, "error": e}));
        };
        // The agent's tools watch the design from when they start, a message in progress or not
        // (#29607): the window answers with the design's id and revision, and the connection is
        // sent a line on each change. It changes nothing and no message counts it.
        if req.method == "control.subscribe" {
            match gate::request(&req.method, &req.params, 0) {
                gate::Verdict::Refuse(e) => refuse(req, e),
                _ => foreground_held.as_deref_mut().unwrap_or(&mut *out_held).push_back(req),
            }
            continue;
        }
        let review = req.method == "engine.execute"
            && req.params.get("command").or_else(|| req.params.get("id")).and_then(Value::as_str) == Some(HOLE_REVIEW_COMMAND);
        if !review {
            if let Err(error) = crate::plugins::normalize_request(session, &req.method, &mut req.params) {
                refuse(req, error);
                continue;
            }
            // What runs after the gate is what the gate decided on: the registered command ids.
            gate::canonicalize(&req.method, &mut req.params);
        }
        let undo_len = session.undo.len();
        // The agent's own mode (#19571): in plan mode nothing in the design changes; after a plan
        // approved with "manually approve edits", each change asks.
        let (plans_only, edits_ask) = (chat.plans_only(), chat.edits_ask());
        let Some(turn) = chat.turn.as_mut() else {
            refuse(req, "the agent chat has no message in progress".into());
            continue;
        };
        req.chat_turn = Some(Arc::clone(&turn.active));
        // An agent program has the machine already; an endpoint's model, or an agent not known,
        // reaches files only through the app (`ControlRequest::app_only`).
        req.app_only = chat.running_kind != Some(agents::Kind::Acp);
        turn.requests += 1;
        if req.app_only {
            add_chat_folders(&mut req.params, &working_dir(), &preferences.agent_allowed_paths);
        }
        // Explicit review is a held, in-app-only action. It does not inherit the
        // permission setting or an Always allow answer for a normal Hole.
        if review {
            if plans_only {
                chat.gate_refused(PLAN_MODE_REFUSAL);
                refuse(req, PLAN_MODE_REFUSAL.into());
                continue;
            }
            hold_hole_review(chat, session, req, foreground);
            continue;
        }
        let undo_left = undo_len.saturating_sub(turn.start_undo.get::<UndoMark>().map_or(0, |m| m.depth));
        // The permission mode (the agent's own, else the global one) and "always allow" answers.
        let mode = policy_mode.unwrap_or_else(|| agents::mode_for(preferences, &chat.running_id));
        let tool = gate::tool_key(&req.method, &req.params);
        let always = policy_mode.is_none() && agents::always_allowed(preferences, &chat.running_id, &tool);
        // For an endpoint's model, plugin runs, named tools and importers ask in every mode, alone
        // or as a batch step.
        let plugin_run = gate::runs_plugin(&req.method, &req.params) || crate::plugins::runs_plugin_code(session, &req.method, &req.params);
        // An ACP agent has the machine already: it is asked nothing about files, plugin runs or
        // uploads. An endpoint's model, or an agent not known, is (`gate::Reach`).
        let reach = if chat.running_kind == Some(agents::Kind::Acp) { gate::Reach::OwnFiles } else { gate::Reach::AppOnly };
        // A request that names its design replaces the one shown, if it replaces any.
        let unsaved = match shown_unsaved {
            Some(shown) if names_document(&req) => shown,
            _ => has_unsaved_changes(session),
        };
        let judged = gate::request_on(&req.method, &req.params, undo_left, reach, unsaved);
        // A question the gate asks is covered only by answers for each command that asks it (a
        // batch's file steps by their own ids), never by an answer for some other batch.
        let (tool, always) = if matches!(judged, gate::Verdict::Ask(_)) {
            let keys = gate::asking_keys_on(&req.method, &req.params, undo_left, reach, unsaved);
            let always = policy_mode.is_none() && keys.iter().all(|k| agents::always_allowed(preferences, &chat.running_id, k));
            (keys.join("\n"), always)
        } else {
            (tool, always)
        };
        let verdict = match judged {
            gate::Verdict::Ask(_) if !plugin_run && (mode == agents::Mode::All || always) => gate::Verdict::Run { change: true },
            gate::Verdict::Run { change: true } if mode == agents::Mode::Ask && !always => {
                gate::Verdict::Ask(gate::describe(&req.method, &req.params))
            }
            v => v,
        };
        let verdict = match verdict {
            // Neither Allow everything nor an earlier "always allow" overrides plan mode.
            gate::Verdict::Run { change: true } | gate::Verdict::Ask(_) if plans_only => gate::Verdict::Refuse(PLAN_MODE_REFUSAL.into()),
            gate::Verdict::Run { change: true } if edits_ask && !always => gate::Verdict::Ask(gate::describe(&req.method, &req.params)),
            v => v,
        };
        // Stopped, but the call it was on still has to go back (#39579): taking the design back to
        // the checkpoint that call began with runs without a question, as long as nobody else
        // changed the design since, and nothing else changes it any more. Only for a backend that
        // knows which call it is on: an agent program's requests are judged as ever.
        let own_call = chat.backend.as_ref().and_then(|b| b.tool_call());
        let to = gate::goes_back(&req.method, &req.params);
        // A call given up on may undo its steps only now, in a later message even: there it would
        // take away what was made since, so it is refused whether that message is stopped or not.
        let late = |c: &Undoable| Some(c.checkpoint) == to && chat.backend.as_ref().is_some_and(|b| b.call_left_behind(c.call));
        if chat.left_behind.iter().any(late) && !turn.call.as_ref().is_some_and(|c| Some(c.checkpoint) == to) {
            refuse(req, format!("{} the message it belongs to has ended", solidcraft_control::NOT_RUN));
            continue;
        }
        if let Some(c) = turn.call.as_mut().filter(|c| late(c))
            && !c.go_back(session, &mut req.params, preferences.agent_shared_session)
        {
            refuse(req, format!("{} the design was changed in the meantime", solidcraft_control::NOT_RUN));
            continue;
        }
        let verdict = match verdict {
            gate::Verdict::Run { change: true } | gate::Verdict::Ask(_) if own_call.is_some() && (chat.stopped || chat.steering) => {
                let call = turn.call.as_mut().filter(|c| Some(c.call) == own_call && Some(c.checkpoint) == to);
                // With a conversation for each tab, what the call began with in another tab's design
                // is not known here: its steps stay there, which nothing else would say.
                let elsewhere = call.is_none()
                    && to.is_some()
                    && req.params["params"]["forget"] != true
                    && req.params.get("document").is_some_and(|named| !named.is_null() && *named != json!(session.document_id));
                if !call.is_some_and(|c| c.go_back(session, &mut req.params, preferences.agent_shared_session)) {
                    if elsewhere {
                        let text = tr!("ui.agent_chat_stopped_other_tab").to_string();
                        if !matches!(chat.items.last(), Some(Item::Notice { text: last, .. }) if *last == text) {
                            chat.notice(text, false);
                        }
                    }
                    refuse(req, format!("{} the user stopped the message", solidcraft_control::NOT_RUN));
                    continue;
                }
                gate::Verdict::Run { change: false }
            }
            v => v,
        };
        match verdict {
            gate::Verdict::Run { change } => {
                if change {
                    if turn.changes >= limit {
                        let first = !turn.limit_told;
                        turn.limit_told = true;
                        refuse(req, format!("the limit of {limit} changes for one message is reached: tell the user what is left to do"));
                        if first {
                            chat.notice(tr!("ui.agent_chat_limit", limit = &limit.to_string()), false);
                        }
                        continue;
                    }
                    turn.changes += 1;
                }
                if let Some(doc_queue) = document_routed_held.as_deref_mut()
                    && names_document(&req)
                {
                    doc_queue.push_back(req);
                } else if let Some(fg) = foreground_held.as_deref_mut()
                    && requires_foreground_in_shared_session(&req)
                {
                    fg.push_back(req);
                } else {
                    out_held.push_back(req);
                }
            }
            gate::Verdict::Ask(title) => {
                chat.next_approval += 1;
                let id = chat.next_approval;
                chat.push(Item::Approval { id, title, tool, answer: None });
                chat.held.push(Held { id, req, since: crate::now_ms(), review: None });
            }
            gate::Verdict::Refuse(e) => {
                chat.gate_refused(&e);
                refuse(req, e);
            }
            // A mistyped id: the agent hears what the engine would have said, and nothing runs.
            gate::Verdict::Unknown(e) => refuse(req, e),
        }
    }
    chat.tools_rx = Some(rx);
    // Questions nobody answered: the agent stopped waiting long ago.
    let now = crate::now_ms();
    let stale: Vec<_> = chat
        .held
        .iter()
        .filter_map(|held| {
            if let Some(review) = &held.review
                && !matches_review_document(session, &review.document)
            {
                Some((held.id, "the design changed before the Hole proposal was applied"))
            } else if held.review.is_some() && held.req.ticket.is_cancelled() {
                Some((held.id, "the agent cancelled this call"))
            } else if now - held.since > APPROVAL_TIMEOUT_MS {
                Some((held.id, "nobody answered in time"))
            } else {
                None
            }
        })
        .collect();
    for (id, why) in stale {
        approve_with_on(chat, out_held, id, false, why);
    }
}

/// Read what the agent sent since the last frame, its tool requests, and the agent search.
/// Files read off the window thread join the message as they are done, where their ids put them;
/// a refused one says why.
pub(crate) fn take_loaded(app: &mut SolveApp, ctx: &egui::Context) {
    take_loaded_on(&mut app.agent_chat, ctx);
}

fn take_loaded_on(chat: &mut AgentChat, ctx: &egui::Context) {
    use std::sync::mpsc::TryRecvError;
    let mut i = 0;
    while i < chat.loading.len() {
        let name = chat.loading[i].name.clone();
        let done = match &chat.loading[i].what {
            Reading::File(rx) => match rx.try_recv() {
                Ok(read) => Some(read),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(tr!("ui.agent_chat_file_error", name = &name, error = "stopped"))),
            },
            Reading::Import(rx) => match rx.try_recv() {
                Ok(answer) if answer["ok"].as_bool() == Some(true) => Some(Ok(attach::Attachment::imported(name))),
                Ok(answer) => {
                    let why = answer["error"].as_str().unwrap_or_default().to_string();
                    Some(Err(tr!("ui.agent_chat_import_failed", name = &name, error = &why)))
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(tr!("ui.agent_chat_import_failed", name = &name, error = "stopped"))),
            },
        };
        match done {
            None => i += 1,
            Some(read) => {
                let l = chat.loading.remove(i);
                match read {
                    Ok(file) => {
                        chat.place(l.id, file);
                    }
                    Err(e) => chat.notice(e, true),
                }
            }
        }
    }
    if !chat.loading.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}

#[allow(clippy::too_many_arguments)]
fn poll_background_events(
    chat: &mut AgentChat,
    session: &mut solidcraft_engine::Session,
    cam: &solidcraft_viewport::Camera,
    preferences: &mut crate::prefs::Prefs,
    policy: &crate::policy::Policy,
    entries: &[agents::Entry],
    viewport_dark: bool,
    show_grid: bool,
) -> bool {
    let mut turn_ended = false;
    let events = chat.backend.as_mut().map(|b| b.poll()).unwrap_or_default();
    for e in events {
        let ready = matches!(e, Event::Ready { .. });
        let config_arrived = matches!(e, Event::ConfigOptions(_));
        let modes_arrived = matches!(e, Event::Modes { ref available, .. } if !available.is_empty());
        let models_arrived = matches!(e, Event::Models { ref available, .. } if !available.is_empty());
        let configured = matches!(e, Event::ConfigOptionFinished { .. });
        let confirmed_model = match &e {
            Event::ConfigOptionFinished { id, result: Ok(options) } => {
                options.iter().find(|o| is_model_option(o)).filter(|o| o.id == *id).map(|o| o.current_value.clone())
            }
            _ => None,
        };
        let refused = if matches!(e, Event::ModelRejected(_)) { chat.model_revert.as_ref().map(|r| r.saved.clone()) } else { None };
        match chat.on_event(e) {
            Some(Outcome::TurnEnd) => {
                end_turn_on(chat, session);
                after_turn_background(chat, session, cam, preferences, entries, viewport_dark, show_grid);
                turn_ended = true;
            }
            Some(Outcome::Permission(Question { key, .. })) if chat.turn.is_none() => {
                if let Some(b) = chat.backend.as_mut() {
                    b.answer_permission(key, None);
                }
            }
            Some(Outcome::Permission(question)) => {
                let claude = runs_claude_code_on(chat, entries);
                on_permission_on(chat, question, preferences, policy, claude);
            }
            Some(Outcome::Unasked { tool }) => {
                let key = if acp::CLAUDE_PLAN_TOOLS.contains(&tool.as_str()) { "ui.ai_unasked_write" } else { "ui.ai_unasked_read" };
                chat.push(Item::Notice { text: solidcraft_ui_text::format(key, &[("tool", &tool)]), error: true });
                if chat.turn.is_some() {
                    cancel_on(chat);
                }
            }
            None => {}
        }
        if config_arrived || confirmed_model.is_some() || (models_arrived && chat.config_options.is_none()) {
            cache_models_for(preferences, &chat.running_id, &chat.models);
        }
        if (config_arrived || configured)
            && let Some(options) = &chat.config_options
        {
            cache_config_options_for(preferences, &chat.running_id, options);
        }
        if modes_arrived && chat.config_options.is_none() {
            cache_legacy_modes_for(preferences, &chat.running_id, &chat.modes, &chat.mode);
        }
        if let Some(model) = confirmed_model {
            preferences.agent_models.insert(chat.running_id.clone(), model.clone());
            if let Some(a) = preferences.agents.iter_mut().find(|a| a.id == chat.running_id && a.kind.is_api()) {
                a.model = model;
            }
        }
        match refused {
            Some(Some(saved)) => {
                preferences.agent_models.insert(chat.running_id.clone(), saved);
            }
            Some(None) => {
                preferences.agent_models.remove(&chat.running_id);
            }
            None => {}
        }
        if ready || (config_arrived && chat.state() == State::Ready) {
            apply_saved_model_on(chat, preferences);
        } else if models_arrived && chat.config_options.is_none() && chat.state() == State::Ready {
            let agent_id = chat.running_id.clone();
            sync_visible_model_selection_on(chat, preferences, &agent_id);
        }
        if configured && !chat.config_pending && chat.state() == State::Ready {
            let agent_id = chat.running_id.clone();
            sync_visible_model_selection_on(chat, preferences, &agent_id);
        }
        if (ready || configured)
            && !chat.config_pending
            && chat.config_options.is_some()
            && let Some(mode) = chat.restore_mode.take()
            && mode != chat.mode
        {
            set_mode_on(chat, &mode);
        }
        if (ready || config_arrived || configured || modes_arrived) && !chat.config_pending {
            apply_saved_config_options_on(chat, preferences);
        }
        if (ready || configured)
            && !chat.config_pending
            && let Some((text, image, at, files, request)) = chat.queued.take()
        {
            chat.queued_from_control = false;
            chat.queued_control_tab = None;
            let view_png =
                image.then(|| crate::control::view_png_for(session, cam, preferences, viewport_dark, show_grid, VIEW_IMAGE.0, VIEW_IMAGE.1));
            start_turn_with_on(chat, session, None, text, image, at, files, Some(request), None, view_png);
        }
    }
    turn_ended
}

fn after_turn_background(
    chat: &mut AgentChat,
    session: &solidcraft_engine::Session,
    cam: &solidcraft_viewport::Camera,
    preferences: &crate::prefs::Prefs,
    entries: &[agents::Entry],
    viewport_dark: bool,
    show_grid: bool,
) {
    let reason = chat.ended.take().unwrap_or_default();
    let steering = std::mem::take(&mut chat.steering);
    if chat.state() != State::Ready || chat.pending.is_empty() {
        return;
    }
    let interrupted = if steering && !matches!(reason.as_str(), "auth" | "error") {
        reason == "cancelled"
    } else if !chat.stopped && reason.is_empty() {
        false
    } else {
        return;
    };
    let takes_paths = agents::pick_entry(entries, chat.agent_id.as_deref(), &preferences.agent_default).is_some_and(|e| !e.kind.is_api());
    let max = if takes_paths { attach::MAX_ON_MESSAGE } else { attach::MAX_FILES };
    chat.pending_edit = None;
    let all = std::mem::take(&mut chat.pending);
    let image = all.iter().any(|p| p.image);
    let mut files = Vec::new();
    let mut context = Context::default();
    let mut quotes = Vec::new();
    let mut texts = Vec::new();
    let mut requests = Vec::new();
    for p in all {
        let by = context.last_group();
        let quote_by = quotes.iter().map(|q: &QuotePill| q.id).max().unwrap_or(0);
        files.extend(p.files);
        context.merge(p.context.shifted(by));
        for q in p.quotes {
            quotes.push(QuotePill { id: q.id.saturating_add(quote_by), label: q.label, full_text: q.full_text });
        }
        let request = p.request.unwrap_or_else(|| typed_request(&p.text));
        if !request.is_empty() {
            requests.push(request);
        }
        if !p.text.trim().is_empty() {
            let shifted = pills::shift(&p.text, by);
            texts.push(pills::shift_quotes(&shifted, quote_by));
        }
    }
    let request = typed_request(&requests.join("\n\n"));
    let (files, left) = within_caps(files, max);
    if !left.is_empty() {
        let max = if files.len() >= max { max } else { attach::MAX_FILES }.to_string();
        chat.notice(tr!("ui.agent_chat_files_left_out", max = &max, files = &left.join(", ")), true);
    }
    let text: String = texts.join("\n\n").chars().take(MAX_PROMPT).collect();
    let pictures = files
        .iter()
        .filter_map(|f| match &f.content {
            attach::Content::Picture { bytes, .. } => Some(Picture::shared(Arc::clone(bytes), f.name.clone(), false)),
            _ => None,
        })
        .collect();
    chat.push(Item::User {
        text: text.clone(),
        image,
        pictures,
        context: context.clone(),
        files: files.iter().filter(|f| !f.is_picture()).map(|f| f.name.clone()).collect(),
        quotes: quotes.clone(),
    });
    chat.chips_version += 1;
    let at = chat.items.len().checked_sub(1);
    let words = format_prompt_with_quotes(&text, &quotes).chars().take(MAX_PROMPT).collect();
    let prompt = Prompt { words, context };
    let view_png = image.then(|| crate::control::view_png_for(session, cam, preferences, viewport_dark, show_grid, VIEW_IMAGE.0, VIEW_IMAGE.1));
    start_turn_with_on(chat, session, None, prompt, image, at, files, Some(request), interrupted.then_some(INTERRUPT_NOTE), view_png);
}

fn poll_background_chats(app: &mut SolveApp, ctx: &egui::Context) {
    if app.docs.background().next().is_none() {
        return;
    }
    let viewport_dark = app.viewport_dark();
    let show_grid = app.ui.show_grid;
    let entries = agents::entries(app);
    let current_tab = app.docs.current_tab();
    let slot_count = app.docs.count();
    let mut release_idle = false;
    for idx in 0..slot_count {
        if idx == app.docs.active {
            continue;
        }
        let Some(slot) = app.docs.slot_mut(idx) else { continue };
        let slot_tab = slot.tab;
        let redirected = slot.agent_chat.target_tab().filter(|&t| t != slot_tab);
        if let Some(target) = redirected {
            let mut chat = std::mem::take(&mut slot.agent_chat);
            let cam_copy = slot.cam;
            let SolveApp { session, chat_jobs, control_held, docs, preferences, policy, agent_chat, .. } = app;
            take_loaded_on(&mut chat, ctx);
            let mut slot_turn_ended = false;
            if target == current_tab {
                slot_turn_ended = poll_background_events(&mut chat, session, &cam_copy, preferences, policy, &entries, viewport_dark, show_grid);
                for (id, signed_in) in chat.login_results.drain() {
                    agent_chat.login_results.insert(id.clone(), signed_in);
                    agent_chat.settings.tests.remove(&id);
                }
                for (endpoint, models) in chat.models_cache.drain() {
                    agent_chat.models_cache.insert(endpoint, models);
                }
                pump_tools_for(&mut chat, session, preferences, policy, &mut chat_jobs.held, Some(control_held), None, false, None);
            } else if let Some(target_slot) = docs.slot_for_tab_mut(target) {
                slot_turn_ended = poll_background_events(
                    &mut chat,
                    &mut target_slot.session,
                    &target_slot.cam,
                    preferences,
                    policy,
                    &entries,
                    viewport_dark,
                    show_grid,
                );
                release_idle |= slot_turn_ended;
                for (id, signed_in) in chat.login_results.drain() {
                    agent_chat.login_results.insert(id.clone(), signed_in);
                    agent_chat.settings.tests.remove(&id);
                }
                for (endpoint, models) in chat.models_cache.drain() {
                    agent_chat.models_cache.insert(endpoint, models);
                }
                pump_tools_for(
                    &mut chat,
                    &mut target_slot.session,
                    preferences,
                    policy,
                    &mut target_slot.jobs.chat_jobs.held,
                    Some(control_held),
                    Some(&mut chat_jobs.held),
                    false,
                    Some(has_unsaved_changes(session)),
                );
            }
            let target_busy = if target == current_tab {
                app.chat_jobs.has_chat_work()
            } else {
                app.docs.slot_for_tab(target).is_some_and(|s| s.jobs.chat_jobs.has_chat_work())
            };
            #[cfg(not(target_arch = "wasm32"))]
            let store = slot_turn_ended.then(|| store_for(app)).flatten();
            if let Some(slot) = app.docs.slot_mut(idx) {
                if target_busy {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                } else if matches!(chat.state(), State::Busy | State::Starting) || !chat.held.is_empty() {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
                slot.agent_chat = chat;
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(store) = store
                    && let Some(key) = store_key_for_slot_mut(&store, slot, true)
                {
                    let _ = persist_chat(&store, &key, &mut slot.agent_chat);
                }
            }
            continue;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let bg_store = store_for(app);
        let SolveApp { session: shown, docs, preferences, policy, agent_chat, control_held, chat_jobs, .. } = app;
        let shown_unsaved = has_unsaved_changes(shown);
        let Some(slot) = docs.slot_mut(idx) else { continue };
        take_loaded_on(&mut slot.agent_chat, ctx);
        let slot_turn_ended =
            poll_background_events(&mut slot.agent_chat, &mut slot.session, &slot.cam, preferences, policy, &entries, viewport_dark, show_grid);
        if slot_turn_ended {
            release_idle = true;
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(store) = bg_store.as_ref()
                && let Some(key) = store_key_for_slot_mut(store, slot, true)
            {
                let _ = persist_chat(store, &key, &mut slot.agent_chat);
            }
        }
        for (id, signed_in) in slot.agent_chat.login_results.drain() {
            agent_chat.login_results.insert(id.clone(), signed_in);
            agent_chat.settings.tests.remove(&id);
        }
        for (endpoint, models) in slot.agent_chat.models_cache.drain() {
            agent_chat.models_cache.insert(endpoint, models);
        }
        pump_tools_for(
            &mut slot.agent_chat,
            &mut slot.session,
            preferences,
            policy,
            &mut slot.jobs.chat_jobs.held,
            (!preferences.agent_follow_opened_tabs).then_some(control_held),
            Some(&mut chat_jobs.held),
            false,
            Some(shown_unsaved),
        );
        if slot.jobs.chat_jobs.has_chat_work() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else if matches!(slot.agent_chat.state(), State::Busy | State::Starting) || !slot.agent_chat.held.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
    if release_idle {
        crate::documents::release_idle_background_forms(app);
    }
}

pub fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    settings::poll_tests(&mut app.agent_chat);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(rx) = &app.agent_chat.detecting
        && let Ok(d) = rx.try_recv()
    {
        for found in &d.found {
            app.agent_chat.login_results.remove(found.id);
            app.agent_chat.settings.tests.remove(found.id);
        }
        app.agent_chat.detection = Some(d);
        app.agent_chat.detecting = None;
    }
    // AI features turned off: nothing keeps running, nothing is looked for.
    if !shown(app) {
        // Turned back on later, AI features don't connect as if SolidCraft were starting.
        app.agent_chat.connect_at_start = false;
        app.agent_chat.clear_model_probes(false);
        crate::documents::disconnect_background_chats(app, false);
        if app.agent_chat.backend.is_some() || app.agent_chat.open {
            disconnect(app);
            app.agent_chat.open = false;
        }
        bridge::poll_waits(app, ctx);
        return;
    }
    take_loaded(app, ctx);
    sync_all_instructions(app);
    let events = app.agent_chat.backend.as_mut().map(|b| b.poll()).unwrap_or_default();
    for e in events {
        let ready = matches!(e, Event::Ready { .. });
        let config_arrived = matches!(e, Event::ConfigOptions(_));
        let modes_arrived = matches!(e, Event::Modes { ref available, .. } if !available.is_empty());
        let models_arrived = matches!(e, Event::Models { ref available, .. } if !available.is_empty());
        let configured = matches!(e, Event::ConfigOptionFinished { .. });
        let confirmed_model = match &e {
            Event::ConfigOptionFinished { id, result: Ok(options) } => {
                options.iter().find(|o| is_model_option(o)).filter(|o| o.id == *id).map(|o| o.current_value.clone())
            }
            _ => None,
        };
        let refused = if matches!(e, Event::ModelRejected(_)) { app.agent_chat.model_revert.as_ref().map(|r| r.saved.clone()) } else { None };
        match app.agent_chat.on_event(e) {
            Some(Outcome::TurnEnd) => {
                let ended_on_other_tab = !is_turn_on_active_tab(app);
                let target_tab = app.agent_chat.target_tab();
                end_turn(app);
                #[cfg(not(target_arch = "wasm32"))]
                persist_active_now(app);
                after_turn(app, ctx, ended_on_other_tab);
                if ended_on_other_tab && let Some(tab) = target_tab {
                    crate::documents::release_background_forms_for_tab(app, tab);
                }
            }
            Some(Outcome::Permission(Question { key, .. })) if app.agent_chat.turn.is_none() => {
                if let Some(b) = app.agent_chat.backend.as_mut() {
                    b.answer_permission(key, None);
                }
            }
            Some(Outcome::Permission(question)) => on_permission(app, question),
            Some(Outcome::Unasked { tool }) => {
                // Claude Code's reads and writes must ask (its session's ask rule) so that the chat
                // can check each one; one that didn't means its adapter no longer honours the rule.
                let key = if acp::CLAUDE_PLAN_TOOLS.contains(&tool.as_str()) { "ui.ai_unasked_write" } else { "ui.ai_unasked_read" };
                app.agent_chat.push(Item::Notice { text: solidcraft_ui_text::format(key, &[("tool", &tool)]), error: true });
                if app.agent_chat.turn.is_some() {
                    cancel(app);
                }
            }
            None => {}
        }
        if config_arrived || confirmed_model.is_some() || (models_arrived && app.agent_chat.config_options.is_none()) {
            cache_models_for(&mut app.preferences, &app.agent_chat.running_id, &app.agent_chat.models);
        }
        if (config_arrived || configured)
            && let Some(options) = &app.agent_chat.config_options
        {
            cache_config_options_for(&mut app.preferences, &app.agent_chat.running_id, options);
        }
        if modes_arrived && app.agent_chat.config_options.is_none() {
            cache_legacy_modes_for(&mut app.preferences, &app.agent_chat.running_id, &app.agent_chat.modes, &app.agent_chat.mode);
        }
        if let Some(model) = confirmed_model {
            app.preferences.agent_models.insert(app.agent_chat.running_id.clone(), model.clone());
            if let Some(a) = app.preferences.agents.iter_mut().find(|a| a.id == app.agent_chat.running_id && a.kind.is_api()) {
                a.model = model;
            }
        }
        match refused {
            Some(Some(saved)) => {
                app.preferences.agent_models.insert(app.agent_chat.running_id.clone(), saved);
            }
            Some(None) => {
                app.preferences.agent_models.remove(&app.agent_chat.running_id);
            }
            None => {}
        }
        if ready || (config_arrived && app.agent_chat.state() == State::Ready) {
            apply_saved_model(app);
        } else if models_arrived && app.agent_chat.config_options.is_none() && app.agent_chat.state() == State::Ready {
            let agent_id = app.agent_chat.running_id.clone();
            sync_visible_model_selection_on(&mut app.agent_chat, &mut app.preferences, &agent_id);
        }
        if configured && !app.agent_chat.config_pending && app.agent_chat.state() == State::Ready {
            let agent_id = app.agent_chat.running_id.clone();
            sync_visible_model_selection_on(&mut app.agent_chat, &mut app.preferences, &agent_id);
        }
        if (ready || configured)
            && !app.agent_chat.config_pending
            && app.agent_chat.config_options.is_some()
            && let Some(mode) = app.agent_chat.restore_mode.take()
            && mode != app.agent_chat.mode
        {
            set_mode(app, &mode);
        }
        if (ready || config_arrived || configured || modes_arrived) && !app.agent_chat.config_pending {
            apply_saved_config_options_on(&mut app.agent_chat, &app.preferences);
        }
        if ready {
            drop_closed_control_pending(app);
        }
        if (ready || configured)
            && !app.agent_chat.config_pending
            && let Some((text, image, at, files, request)) = app.agent_chat.queued.take()
        {
            app.agent_chat.queued_from_control = false;
            app.agent_chat.queued_control_tab = None;
            start_turn_with(app, text, image, at, files, Some(request), None);
        }
    }
    // Looking at the panel is seeing a turn's end, however long ago it came (or just now).
    if app.agent_chat.open {
        app.agent_chat.unread_done = false;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        settings::poll_capabilities(app, ctx);
        settings::poll_listing(app, ctx);
        connect_at_start(app, ctx);
        poll_model_probes(app, ctx);
    }
    pump_tools(app);
    if !app.preferences.agent_shared_session {
        poll_background_chats(app, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        persist_background_debounced(app);
    }
    #[cfg(not(target_arch = "wasm32"))]
    persist_active_debounced(app);
    if !app.agent_chat.held.is_empty()
        || app.agent_chat.state() == State::Busy
        || (app.preferences.agent_shared_session && app.docs.background_mut().any(|s| s.jobs.chat_jobs.is_busy()))
    {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    bridge::poll_waits(app, ctx);
}

/// Look for installed agents in the background (cached; Refresh looks again).
#[cfg(not(target_arch = "wasm32"))]
pub fn refresh(app: &mut SolveApp, ctx: &egui::Context) {
    if app.agent_chat.detecting.is_some() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let looking = crate::worker::spawn("agent discovery", move || {
        let _ = tx.send(discover::detect());
        ctx.request_repaint();
    });
    // No thread to look on (#26214): nothing is being looked for, so it can be asked for again.
    if looking.is_ok() {
        app.agent_chat.detecting = Some(rx);
    }
}

/// Choose the model for this chat (the header's model picker): the agent switches to it, and it is
/// remembered for this agent; an API endpoint's agent also keeps it as its default model.
pub fn set_model(app: &mut SolveApp, model: &str) {
    set_model_on(&mut app.agent_chat, &mut app.preferences, model);
}

pub(crate) fn is_model_option(option: &acp::ConfigOption) -> bool {
    option.category == "model" || option.id == "model"
}

/// Configured visible-model allowlist for `agent_id` (empty means show every model).
pub(crate) fn visible_models_for<'a>(preferences: &'a crate::prefs::Prefs, agent_id: &str) -> &'a [String] {
    preferences.agent_visible_models.get(agent_id).map_or(&[], Vec::as_slice)
}

/// Filter `models` to `allowed` when non-empty, appending synthetic entries for any custom allowlist
/// IDs not returned by the agent when it takes typed model IDs (`custom`): otherwise picking one
/// could only fail.
pub(crate) fn filter_visible_models(models: &[acp::ModelInfo], allowed: &[String], custom: bool) -> Vec<acp::ModelInfo> {
    if allowed.is_empty() {
        return models.to_vec();
    }
    let mut out: Vec<acp::ModelInfo> = models.iter().filter(|m| allowed.iter().any(|id| id == &m.id)).cloned().collect();
    if !custom {
        return out;
    }
    for id in allowed {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !out.iter().any(|m| m.id == trimmed) {
            out.push(acp::ModelInfo { id: trimmed.to_owned(), name: trimmed.to_owned(), description: String::new() });
        }
    }
    out
}

/// Filter ACP `choices` to `allowed` when non-empty, appending synthetic choices for any custom
/// allowlist IDs not listed by the agent when it takes typed model IDs (`custom`).
pub(crate) fn filter_visible_config_choices(choices: &[acp::ConfigChoice], allowed: &[String], custom: bool) -> Vec<acp::ConfigChoice> {
    if allowed.is_empty() {
        return choices.to_vec();
    }
    let mut out: Vec<acp::ConfigChoice> = choices.iter().filter(|c| allowed.iter().any(|id| id == &c.value)).cloned().collect();
    if !custom {
        return out;
    }
    for id in allowed {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !out.iter().any(|c| c.value == trimmed) {
            out.push(acp::ConfigChoice { value: trimmed.to_owned(), name: trimmed.to_owned(), description: String::new(), group: None });
        }
    }
    out
}

fn first_allowed_model(chat: &AgentChat, allowed: &[String]) -> Option<String> {
    allowed.iter().map(|id| id.trim()).find(|id| !id.is_empty() && chat.models.iter().any(|m| m.id == *id)).map(str::to_owned).or_else(|| {
        chat.custom_models_accepted()
            .then(|| allowed.iter().map(|id| id.trim()).find(|id| !id.is_empty() && model_id_valid(id)).map(str::to_owned))
            .flatten()
    })
}

fn select_model_or_custom_on(chat: &mut AgentChat, preferences: &mut crate::prefs::Prefs, model: &str) {
    if chat.models.iter().any(|m| m.id == model) {
        set_model_on(chat, preferences, model);
        return;
    }
    if !model_id_valid(model) || !chat.custom_models_accepted() {
        return;
    }
    if let Some(id) = chat.config_options.as_ref().and_then(|opts| opts.iter().find(|o| is_model_option(o)).map(|o| o.id.clone())) {
        if set_config_option_checked_on(chat, &id, model, false) {
            chat.typed_model = Some(model.to_string());
        }
        return;
    }
    send_model_on(chat, preferences, model);
}

/// Switch a running idle session whose active model is outside `agent_visible_models` onto the first
/// allowed model so changing Preferences takes effect immediately in the Assistant header.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn sync_visible_model_selection(app: &mut SolveApp, agent_id: &str) {
    sync_visible_model_selection_on(&mut app.agent_chat, &mut app.preferences, agent_id);
}

fn sync_visible_model_selection_on(chat: &mut AgentChat, preferences: &mut crate::prefs::Prefs, agent_id: &str) {
    if !chat.state().running() || chat.running_id != agent_id || chat.state() == State::Busy || chat.config_pending {
        return;
    }
    let allowed = visible_models_for(preferences, agent_id).to_vec();
    if allowed.is_empty() || allowed.iter().any(|id| id.trim() == chat.model) {
        return;
    }
    if let Some(next) = first_allowed_model(chat, &allowed) {
        select_model_or_custom_on(chat, preferences, &next);
    }
}

fn set_model_on(chat: &mut AgentChat, preferences: &mut crate::prefs::Prefs, model: &str) {
    if let Some(options) = chat.config_options.as_ref() {
        let Some(option) = options.iter().find(|x| is_model_option(x)) else {
            return;
        };
        let id = option.id.clone();
        set_config_option_checked_on(chat, &id, model, true);
        return;
    }
    if chat.models.iter().any(|m| m.id == model) {
        send_model_on(chat, preferences, model);
    }
}

/// Whether a model the agent did not list can be sent: an endpoint, an ACP agent with a model
/// option, or a legacy ACP agent that listed models.
pub fn custom_models_accepted(app: &SolveApp) -> bool {
    app.agent_chat.custom_models_accepted()
}

/// The model pickers' search hint: one that takes a typed model id says so (#14369), since
/// the list holds only the models the agent reported.
pub(crate) fn model_search_hint(custom: bool) -> &'static str {
    tr_by_id(if custom { "ui.agent_chat_model_search_or_id" } else { "ui.agent_chat_model_search" })
}

/// A typed model (the pickers' custom row). A listed id goes the usual way, others by the agent's
/// kind; an agent that refuses it keeps its model and the chat says so. Returns whether it was sent.
pub fn set_custom_model(app: &mut SolveApp, text: &str) -> bool {
    let model = text.trim();
    if !model_id_valid(model) || !custom_models_accepted(app) {
        return false;
    }
    let option = app.agent_chat.config_options.as_ref().and_then(|options| options.iter().find(|o| is_model_option(o)));
    if let Some(id) = option.map(|o| o.id.clone()) {
        let sent = set_config_option_checked(app, &id, model, false);
        if sent {
            app.agent_chat.typed_model = Some(model.to_string());
        }
        return sent;
    }
    send_model(app, model);
    true
}

/// Switch a legacy ACP agent or an endpoint to `model`: it shows as current at once and is
/// remembered for this agent; an endpoint also keeps it as its default model.
fn send_model(app: &mut SolveApp, model: &str) {
    send_model_on(&mut app.agent_chat, &mut app.preferences, model);
}

fn send_model_on(chat: &mut AgentChat, preferences: &mut crate::prefs::Prefs, model: &str) {
    let agent = chat.running_id.clone();
    let unlisted = !chat.models.iter().any(|m| m.id == model);
    let entry = || acp::ModelInfo { id: model.to_string(), name: model.to_string(), description: String::new() };
    if unlisted {
        chat.models.insert(0, entry());
        chat.models.truncate(MODEL_LIST_CAP);
    }
    if chat.running_endpoint.is_empty() {
        chat.model_revert = Some(ModelRevert { model: chat.model.clone(), unlisted, saved: preferences.agent_models.get(&agent).cloned() });
    } else if unlisted {
        let cached = chat.models_cache.entry(chat.running_endpoint.clone()).or_default();
        cached.insert(0, entry());
        cached.truncate(MODEL_LIST_CAP);
    }
    if let Some(b) = chat.backend.as_mut() {
        b.set_model(model);
    }
    chat.model = model.to_string();
    chat.model_provider = None;
    if let Some(a) = preferences.agents.iter_mut().find(|a| a.id == agent && a.kind.is_api()) {
        a.model = model.to_string();
    }
    preferences.agent_models.insert(agent.clone(), model.to_string());
    cache_models_for(preferences, &agent, &chat.models);
}

/// Synthetic config option ID representing legacy ACP `session/set_mode` options.
pub(super) const LEGACY_MODE_OPTION_ID: &str = "__legacy_mode__";

/// Persist the discovered model list for `agent_id` in preferences so Preferences remembers each
/// harness's models across restarts.
pub(crate) fn cache_models_for(preferences: &mut crate::prefs::Prefs, agent_id: &str, models: &[acp::ModelInfo]) {
    if agent_id.is_empty() || models.is_empty() {
        return;
    }
    let cached: Vec<agents::CachedAgentModel> = models
        .iter()
        .take(MODEL_LIST_CAP)
        .map(|m| agents::CachedAgentModel {
            id: m.id.clone(),
            name: if m.name.trim().is_empty() { m.id.clone() } else { m.name.clone() },
            description: m.description.clone(),
        })
        .collect();
    preferences.agent_model_cache.insert(agent_id.to_string(), cached);
}

/// Persist non-model ACP configuration options for `agent_id` so Preferences -> Assistant shows
/// harness-specific controls (Session mode, Fast mode, Ultra, Effort, etc.) even while offline.
pub(crate) fn cache_config_options_for(preferences: &mut crate::prefs::Prefs, agent_id: &str, options: &[acp::ConfigOption]) {
    if agent_id.is_empty() {
        return;
    }
    let filtered: Vec<acp::ConfigOption> = options.iter().filter(|o| !is_model_option(o) && !o.options.is_empty()).cloned().collect();
    if !filtered.is_empty() {
        preferences.agent_config_cache.insert(agent_id.to_string(), filtered);
    }
}

/// Persist legacy ACP `session/set_mode` options as a single `Session mode` config option unless
/// richer `ConfigOptions` are already cached for `agent_id`.
pub(crate) fn cache_legacy_modes_for(preferences: &mut crate::prefs::Prefs, agent_id: &str, modes: &[(String, String)], current: &str) {
    if agent_id.is_empty() || modes.is_empty() {
        return;
    }
    let replace = preferences
        .agent_config_cache
        .get(agent_id)
        .is_none_or(|existing| existing.is_empty() || (existing.len() == 1 && existing[0].id == LEGACY_MODE_OPTION_ID));
    if !replace {
        return;
    }
    preferences.agent_config_cache.insert(agent_id.to_string(), vec![legacy_mode_config_option(modes, current)]);
}

fn legacy_mode_config_option(modes: &[(String, String)], current: &str) -> acp::ConfigOption {
    acp::ConfigOption {
        id: LEGACY_MODE_OPTION_ID.to_string(),
        name: "Session mode".to_string(),
        description: String::new(),
        category: "mode".to_string(),
        current_value: current.to_string(),
        options: modes
            .iter()
            .map(|(id, name)| acp::ConfigChoice {
                value: id.clone(),
                name: if name.trim().is_empty() { id.clone() } else { name.clone() },
                description: String::new(),
                group: None,
            })
            .collect(),
    }
}

/// Live (when `agent_id` is running) or cached non-model harness configuration options for `agent_id`,
/// with any saved override in `agent_config_values` reflected as `current_value`.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(super) fn effective_config_options(app: &SolveApp, agent_id: &str) -> Vec<acp::ConfigOption> {
    let mut options: Vec<acp::ConfigOption> = if app.agent_chat.state().running() && app.agent_chat.running_id == agent_id {
        if let Some(live) = &app.agent_chat.config_options {
            live.iter().filter(|o| !is_model_option(o) && !o.options.is_empty()).cloned().collect()
        } else if !app.agent_chat.modes.is_empty() {
            vec![legacy_mode_config_option(&app.agent_chat.modes, &app.agent_chat.mode)]
        } else {
            Vec::new()
        }
    } else {
        app.preferences.agent_config_cache.get(agent_id).cloned().unwrap_or_default()
    };
    if let Some(saved) = app.preferences.agent_config_values.get(agent_id) {
        for option in &mut options {
            if let Some(val) = saved.get(&option.id)
                && option.options.iter().any(|c| &c.value == val)
            {
                option.current_value = val.clone();
            }
        }
    }
    options
}

fn record_saved_config_value(preferences: &mut crate::prefs::Prefs, agent_id: &str, option_id: &str, value: &str) {
    if agent_id.is_empty() || option_id.is_empty() {
        return;
    }
    preferences.agent_config_values.entry(agent_id.to_string()).or_default().insert(option_id.to_string(), value.to_string());
    if let Some(cached) = preferences.agent_config_cache.get_mut(agent_id)
        && let Some(opt) = cached.iter_mut().find(|o| o.id == option_id)
    {
        opt.current_value = value.to_string();
    }
}

/// Apply one unapplied saved harness configuration option on a ready/busy session without looping
/// if an agent declines or coerces a value.
fn apply_saved_config_options_on(chat: &mut AgentChat, preferences: &crate::prefs::Prefs) {
    if chat.config_pending || !matches!(chat.state(), State::Ready | State::Busy) || chat.running_id.is_empty() {
        return;
    }
    let Some(saved) = preferences.agent_config_values.get(&chat.running_id) else {
        return;
    };
    if let Some(options) = &chat.config_options {
        for option in options {
            if is_model_option(option) {
                continue;
            }
            let Some(want) = saved.get(&option.id) else {
                continue;
            };
            let key = (option.id.clone(), want.clone());
            if want == &option.current_value || !option.options.iter().any(|c| &c.value == want) || chat.applied_saved_configs.contains(&key) {
                continue;
            }
            chat.applied_saved_configs.insert(key);
            let id = option.id.clone();
            let val = want.clone();
            if id == options.iter().find(|o| o.category == "mode").map_or("", |o| o.id.as_str()) {
                set_mode_on(chat, &val);
            } else {
                set_config_option_checked_on(chat, &id, &val, true);
            }
            return;
        }
    } else if !chat.modes.is_empty()
        && let Some(want) = saved.get(LEGACY_MODE_OPTION_ID)
    {
        let key = (LEGACY_MODE_OPTION_ID.to_string(), want.clone());
        if want != &chat.mode && chat.modes.iter().any(|(id, _)| id == want) && !chat.applied_saved_configs.contains(&key) {
            chat.applied_saved_configs.insert(key);
            set_mode_on(chat, want);
        }
    }
}

/// Persist and (when active) send a harness configuration option chosen in Preferences -> Assistant.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(super) fn set_agent_config_option(app: &mut SolveApp, agent_id: &str, option_id: &str, value: &str) {
    record_saved_config_value(&mut app.preferences, agent_id, option_id, value);
    if app.agent_chat.state().running() && app.agent_chat.running_id == agent_id {
        if option_id == LEGACY_MODE_OPTION_ID {
            set_mode(app, value);
        } else {
            set_config_option(app, option_id, value);
        }
    }
}

/// Persist and (when active) send an API endpoint's service tier chosen in Preferences -> Assistant.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn set_agent_service_tier(app: &mut SolveApp, entry: &agents::Entry, tier: agents::ServiceTier) {
    if !entry.service_tiers().contains(&tier) {
        return;
    }
    if tier == agents::ServiceTier::Default {
        app.preferences.agent_service_tiers.remove(&entry.id);
    } else {
        app.preferences.agent_service_tiers.insert(entry.id.clone(), tier);
    }
    let is_current = agents::current(app).is_some_and(|cur| cur.id == entry.id);
    let chat = &mut app.agent_chat;
    if chat.running_id == entry.id
        && chat.running_endpoint == entry.base_url
        && let Some(b) = chat.backend.as_mut()
    {
        b.set_service_tier(tier);
    }
    if chat.running_id == entry.id || is_current {
        chat.api_service_tier = (tier != agents::ServiceTier::Default).then_some(ServiceTierChoice {
            agent_id: entry.id.clone(),
            endpoint: entry.base_url.clone(),
            tier,
        });
    }
}

/// A new session is ready: put back the model last chosen for this agent, when it offers it.
fn apply_saved_model(app: &mut SolveApp) {
    apply_saved_model_on(&mut app.agent_chat, &mut app.preferences);
}

fn apply_saved_model_on(chat: &mut AgentChat, preferences: &mut crate::prefs::Prefs) {
    let allowed = visible_models_for(preferences, &chat.running_id).to_vec();
    if let Some(saved) = preferences.agent_models.get(&chat.running_id).cloned()
        && (allowed.is_empty() || allowed.iter().any(|id| id.trim() == saved))
        && (chat.models.iter().any(|m| m.id == saved) || (!allowed.is_empty() && chat.custom_models_accepted() && model_id_valid(&saved)))
    {
        if saved != chat.model {
            select_model_or_custom_on(chat, preferences, &saved);
        }
        return;
    }
    if !allowed.is_empty()
        && !allowed.iter().any(|id| id.trim() == chat.model)
        && let Some(next) = first_allowed_model(chat, &allowed)
    {
        select_model_or_custom_on(chat, preferences, &next);
    }
}

/// Whether the model picker shows: only for an agent that reports models.
pub fn models_shown(app: &SolveApp) -> bool {
    app.agent_chat.models_shown()
}

/// Longest provider name kept from an agent's model list.
const PROVIDER_NAME_CAP: usize = 128;
/// Most models kept for a picker, whether listed or typed.
const MODEL_LIST_CAP: usize = 2000;
/// Longest model id kept from a listing or sent to an agent.
pub const MODEL_ID_CAP: usize = 256;
/// Longest note about a listing that failed or a model the agent refused.
const MODELS_NOTE_CAP: usize = 1024;

/// Whether a model id can go to an agent: not empty, not too long, no control characters.
fn model_id_valid(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= MODEL_ID_CAP && !id.chars().any(char::is_control)
}

/// A model's provider and its name at that provider, when the agent says which provider serves it:
/// a name `Provider · model` (Hermes, OpenCode), a description `Provider: …` (up to a ` • `), or
/// an endpoint's listing whose id reads `vendor/model` and whose description (the endpoint's own
/// name for it) reads `Vendor: Model` (OpenRouter). `None`: the agent names no provider.
pub fn model_provider(m: &acp::ModelInfo) -> Option<(String, String)> {
    let cap = |s: &str| s.trim().chars().take(PROVIDER_NAME_CAP).collect::<String>();
    if let Some((provider, name)) = m.name.split_once(" · ")
        && !provider.trim().is_empty()
        && !name.trim().is_empty()
    {
        return Some((cap(provider), name.trim().to_string()));
    }
    if let Some(rest) = m.description.strip_prefix("Provider:") {
        let provider = rest.lines().next().unwrap_or("").split(" • ").next().unwrap_or("");
        return (!provider.trim().is_empty()).then(|| (cap(provider), m.name.clone()));
    }
    let first_line = m.description.lines().next().unwrap_or("");
    if m.id.contains('/')
        && let Some((vendor, name)) = first_line.split_once(": ")
        && !vendor.trim().is_empty()
        && vendor.chars().count() <= PROVIDER_NAME_CAP
        && !name.trim().is_empty()
    {
        return Some((cap(vendor), name.trim().to_string()));
    }
    None
}

/// How a picker shows `models`: each one's label, the group it folds under and its tooltip. With
/// models from two or more providers the label is the name at the provider, the group the
/// provider and the tooltip the id (or the description where the label already is the id);
/// otherwise the name as it is, no group, and the description.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn model_rows(models: &[acp::ModelInfo]) -> Vec<(String, Option<String>, String)> {
    let mut providers: Vec<String> = Vec::new();
    for m in models {
        let p = provider_of(m);
        if !providers.contains(&p) {
            providers.push(p);
        }
    }
    let grouped = providers.len() >= 2;
    models
        .iter()
        .map(|m| {
            if grouped {
                let (provider, name) = model_provider(m).unwrap_or_else(|| (provider_of(m), m.name.clone()));
                let tip = if name == m.id { m.description.clone() } else { m.id.clone() };
                (name, Some(provider), tip)
            } else {
                (m.name.clone(), None, m.description.clone())
            }
        })
        .collect()
}

/// The provider a model is listed under: its own, or "Other" when the agent names none.
fn provider_of(m: &acp::ModelInfo) -> String {
    model_provider(m).map_or_else(|| tr!("ui.agent_chat_provider_other").to_string(), |(p, _)| p)
}

/// The providers of the agent's models in the order the agent lists them, each with how many
/// models it serves. Empty when the models come from fewer than two providers: one list is enough.
pub fn model_providers(app: &SolveApp) -> Vec<(String, usize)> {
    let allowed = visible_models_for(&app.preferences, &app.agent_chat.running_id);
    app.agent_chat.model_providers_filtered(allowed)
}

/// [`AgentChat::model_providers`] of a model list.
fn providers_of(models: &[acp::ModelInfo]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for m in models {
        let p = provider_of(m);
        match out.iter_mut().find(|(n, _)| *n == p) {
            Some(e) => e.1 += 1,
            None => out.push((p, 1)),
        }
    }
    if out.len() < 2 {
        out.clear();
    }
    out
}

/// The provider whose models the header lists: the one picked while the agent still offers it,
/// else the current model's, else the first. `None` when there is no provider picker.
pub fn shown_provider(app: &SolveApp) -> Option<String> {
    let allowed = visible_models_for(&app.preferences, &app.agent_chat.running_id);
    app.agent_chat.shown_provider_filtered(allowed)
}

/// The models the header's model picker lists, each with the name it shows: with a provider picker,
/// the shown provider's models without the provider in front; otherwise every model as it is named.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn listed_models(app: &SolveApp) -> Vec<(acp::ModelInfo, String)> {
    let allowed = visible_models_for(&app.preferences, &app.agent_chat.running_id);
    let models = filter_visible_models(&app.agent_chat.models, allowed, app.agent_chat.custom_models_accepted());
    let Some(provider) = shown_provider(app) else {
        return models.into_iter().map(|m| (m.clone(), m.name)).collect();
    };
    models
        .into_iter()
        .filter(|m| provider_of(m) == provider)
        .map(|m| {
            let label = model_provider(&m).map_or_else(|| m.name.clone(), |(_, n)| n);
            (m, label)
        })
        .collect()
}

/// Every model the header's picker lists, with its label, the group it folds under and its tooltip
/// ([`model_rows`]).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn grouped_models(app: &SolveApp) -> Vec<(acp::ModelInfo, String, Option<String>, String)> {
    let allowed = visible_models_for(&app.preferences, &app.agent_chat.running_id);
    app.agent_chat.grouped_models_filtered(allowed)
}

/// The provider whose group the header's model picker opens first (the control channel's
/// `provider`). The agent keeps its model until one is chosen. A provider the agent does not offer
/// is ignored.
pub fn set_model_provider(app: &mut SolveApp, provider: &str) {
    if model_providers(app).iter().any(|(n, _)| n == provider) {
        app.agent_chat.model_provider = Some(provider.to_string());
    }
}

/// Switch the agent to one of its own modes (the header's mode picker).
pub fn set_mode(app: &mut SolveApp, mode: &str) {
    let option_id = if let Some(options) = app.agent_chat.config_options.as_ref() {
        options.iter().find(|x| x.category == "mode" && x.options.iter().any(|c| c.value == mode)).map(|x| x.id.clone())
    } else if app.agent_chat.modes.iter().any(|(id, _)| id == mode) {
        Some(LEGACY_MODE_OPTION_ID.to_string())
    } else {
        None
    };
    if let Some(id) = option_id
        && !app.agent_chat.running_id.is_empty()
    {
        let agent_id = app.agent_chat.running_id.clone();
        record_saved_config_value(&mut app.preferences, &agent_id, &id, mode);
    }
    set_mode_on(&mut app.agent_chat, mode);
}

fn set_mode_on(chat: &mut AgentChat, mode: &str) {
    // A mode the user picks replaces what a plan's answer chose.
    chat.manual_edits = None;
    chat.plan_approved = false;
    if let Some(options) = chat.config_options.as_ref() {
        let Some(option) = options.iter().find(|x| x.category == "mode") else {
            return;
        };
        let id = option.id.clone();
        set_config_option_checked_on(chat, &id, mode, true);
        return;
    }
    if chat.modes.iter().any(|(id, _)| id == mode)
        && let Some(b) = chat.backend.as_mut()
    {
        b.set_mode(mode);
        chat.mode = mode.to_string();
        chat.mode_reported();
    }
}

/// Change a reported modern ACP configuration option; only acknowledged snapshots change state.
pub fn set_config_option(app: &mut SolveApp, id: &str, value: &str) {
    if !app.agent_chat.running_id.is_empty()
        && app
            .agent_chat
            .config_options
            .as_ref()
            .and_then(|xs| xs.iter().find(|x| x.id == id))
            .is_some_and(|opt| !is_model_option(opt) && opt.options.iter().any(|c| c.value == value))
    {
        let agent_id = app.agent_chat.running_id.clone();
        record_saved_config_value(&mut app.preferences, &agent_id, id, value);
    }
    set_config_option_checked(app, id, value, true);
}

/// Set the tier for the selected endpoint's next turn. A disconnected chat applies it on connect.
#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
fn set_service_tier(app: &mut SolveApp, tier: agents::ServiceTier) {
    let Some(entry) = agents::current(app) else { return };
    if !entry.service_tiers().contains(&tier) {
        return;
    }
    if tier == agents::ServiceTier::Default {
        app.preferences.agent_service_tiers.remove(&entry.id);
    } else {
        app.preferences.agent_service_tiers.insert(entry.id.clone(), tier);
    }
    let chat = &mut app.agent_chat;
    if chat.running_id == entry.id
        && chat.running_endpoint == entry.base_url
        && let Some(b) = chat.backend.as_mut()
    {
        b.set_service_tier(tier);
    }
    chat.api_service_tier =
        (tier != agents::ServiceTier::Default).then_some(ServiceTierChoice { agent_id: entry.id, endpoint: entry.base_url, tier });
}

/// [`set_config_option`], with a choice the agent did not list (`listed_only` false: a typed
/// model, which the agent may refuse). Returns whether it was sent.
fn set_config_option_checked(app: &mut SolveApp, id: &str, value: &str, listed_only: bool) -> bool {
    set_config_option_checked_on(&mut app.agent_chat, id, value, listed_only)
}

fn set_config_option_checked_on(chat: &mut AgentChat, id: &str, value: &str, listed_only: bool) -> bool {
    let Some(option) = chat.config_options.as_ref().and_then(|xs| xs.iter().find(|x| x.id == id)) else {
        return false;
    };
    if chat.config_pending || !matches!(chat.state(), State::Ready | State::Busy) || (listed_only && !option.options.iter().any(|x| x.value == value))
    {
        return false;
    }
    let Some(b) = chat.backend.as_mut() else { return false };
    b.set_config_option(id, value);
    chat.config_pending = true;
    true
}

/// `ui.agent_chat` on the control channel (tests and screenshots): `enabled`, `command`,
/// `connect_at_start` and `open_at_start` (the launch preferences), `instructions` (the custom
/// instructions, #8220), `open`, `toggle` (show or hide the panel as its button does, unfolding a
/// folded one), `side`, `minimized`, `width`, `refresh`, `connect`, `stop`, `attach` (a file's path, for the
/// next message), `remove_file` (index), `send`, `send_input` (send what is in the message box, as Enter does), `attach_view`, `attach_selection`, `pick` (with `pick_at`: the character of the box the pill goes to),
/// `permission` (an option id, or `"cancel"`), `approve` (`true`/`false`, the oldest held
/// request), `cancel` (Stop), `send_now` (steer: stop, then send the queue), `remove_pending` (index), `undo` (the newest message's changes); returns the panel's state.
pub fn control(app: &mut SolveApp, ctx: &egui::Context, p: &Value) -> Result<Value, String> {
    if let Some(e) = p.get("features").and_then(Value::as_bool) {
        app.preferences.ai_features = e;
        if !e {
            app.agent_chat.clear_model_changes();
        }
    }
    if let Some(b) = p.get("toolbar_button").and_then(Value::as_bool) {
        app.preferences.ai_toolbar_button = b;
    }
    if let Some(b) = p.get("connect_at_start").and_then(Value::as_bool) {
        app.preferences.agent_connect_at_start = b;
    }
    if let Some(b) = p.get("open_at_start").and_then(Value::as_bool) {
        app.preferences.agent_chat_open_at_start = b;
    }
    if let Some(text) = p.get("instructions") {
        let Some(text) = text.as_str() else { return Err("instructions must be text".into()) };
        let capped: String = text.chars().take(acp::INSTRUCTIONS_LIMIT).collect();
        app.preferences.agent_instructions = capped.clone();
        sync_all_instructions_with(app, &capped);
    }
    if let Some(m) = p.get("permissions") {
        let Some(mode) = m.as_str().and_then(agents::Mode::parse) else { return Err("permissions must be ask, edits or all".into()) };
        app.preferences.ai_permissions = mode;
    }
    // Add an agent (as the Add agent dialog does), for tests and screenshots:
    // {id?, name, kind, command | base_url + model + request_timeout_s?}.
    if let Some(a) = p.get("add_agent") {
        let mut a = a.clone();
        // Seconds are rounded and clamped to 30 s ..= 1 h, not refused for being out of range.
        if let Some(t) = a.as_object_mut().and_then(|o| o.get_mut("request_timeout_s")) {
            let secs = t.as_f64().filter(|s| s.is_finite()).ok_or("add_agent: request_timeout_s must be a number of seconds")?;
            *t = json!(agents::request_timeout_s(secs));
        }
        let mut c: agents::AgentConfig = serde_json::from_value(a).map_err(|e| format!("add_agent: {e}"))?;
        if c.id.is_empty() {
            c.id = agents::new_id(&app.preferences, if c.kind.is_api() { c.kind.id() } else { "custom" });
        }
        c.key = false;
        c.allow_insecure_http &= c.kind == agents::Kind::Api;
        c.openai_responses &= c.kind == agents::Kind::Api;
        if app
            .preferences
            .agents
            .iter()
            .any(|old| old.id == c.id && ((old.allow_insecure_http && !c.allow_insecure_http) || old.openai_responses != c.openai_responses))
        {
            disconnect_endpoint(app, &c.id);
        }
        app.preferences.agents.retain(|x| x.id != c.id);
        app.preferences.agents.push(c);
    }
    if let Some(id) = p.get("agent").and_then(Value::as_str) {
        if !agents::entries(app).iter().any(|e| e.id == id) {
            return Err(format!("no agent `{id}`"));
        }
        if app.agent_chat.agent_id.as_deref() != Some(id) {
            disconnect(app);
            app.agent_chat.agent_id = Some(id.to_string());
        }
    }
    // The Add agent dialog: open on a kind (`installed`, `custom`, `api`, `anthropic`), or `false`
    // to close. `anthropic` is an API endpoint on the Anthropic-compatible protocol.
    if let Some(d) = p.get("add_dialog") {
        match d.as_str() {
            Some(k) => {
                let (kind, protocol) = match k {
                    "installed" => (settings::AddKind::Installed, None),
                    "custom" => (settings::AddKind::Custom, None),
                    "api" => (settings::AddKind::Api, Some(agents::Protocol::OpenAi)),
                    "anthropic" => (settings::AddKind::Api, Some(agents::Protocol::Anthropic)),
                    _ => return Err("add_dialog must be installed, custom, api, anthropic or false".into()),
                };
                settings::open_add(app);
                if let Some(a) = app.agent_chat.settings.add.as_mut() {
                    a.kind = kind;
                    if kind != settings::AddKind::Api {
                        a.name.clear();
                    }
                    if let Some(protocol) = protocol {
                        settings::choose_preset(a, protocol, 0);
                    }
                }
            }
            None => app.agent_chat.settings.add = None,
        }
    }
    // The same dialog on an agent you added (by id), filled with what it holds; its key stays hidden.
    if let Some(id) = p.get("edit_dialog") {
        let id = id.as_str().ok_or("edit_dialog must be the id of an agent you added")?;
        if !settings::open_edit(app, id) {
            return Err(format!("edit_dialog: no added agent `{id}`"));
        }
    }
    if let Some(id) = p.get("default_agent").and_then(Value::as_str) {
        app.preferences.agent_default = id.to_string();
    }
    if let Some(m) = p.get("mode").and_then(Value::as_str) {
        set_mode(app, m);
    }
    if let Some(m) = p.get("provider").and_then(Value::as_str) {
        set_model_provider(app, m);
    }
    if let Some(m) = p.get("model").and_then(Value::as_str) {
        if app.agent_chat.models.iter().any(|x| x.id == m) {
            set_model(app, m);
        } else {
            set_custom_model(app, m);
        }
    }
    if let Some(option) = p.get("config_option") {
        let id = option.get("id").and_then(Value::as_str).ok_or("config_option.id must be a string")?;
        let value = option.get("value").and_then(Value::as_str).ok_or("config_option.value must be a string")?;
        set_config_option(app, id, value);
    }
    if !shown(app) {
        return Ok(status(app));
    }
    if let Some(o) = p.get("open").and_then(Value::as_bool) {
        app.agent_chat.open = o;
        if !o {
            app.agent_chat.clear_model_changes();
        }
    }
    if p.get("toggle").and_then(Value::as_bool) == Some(true) {
        toggle(app);
    }
    if let Some(w) = p.get("popped").and_then(Value::as_bool) {
        app.preferences.agent_chat_popped = w;
    }
    let side = match p.get("side").and_then(Value::as_str) {
        Some("left") => Some(solidcraft_engine::panels::Zone::Left),
        Some("right") => Some(solidcraft_engine::panels::Zone::Right),
        Some(_) => return Err("side must be left or right".into()),
        None => None,
    };
    let width = p.get("width").and_then(Value::as_f64).filter(|width| width.is_finite()).map(|width| width as f32);
    let collapsed = p.get("minimized").and_then(Value::as_bool);
    if (side.is_some() || width.is_some() || collapsed.is_some()) && !app.preferences.agent_chat_popped {
        crate::panel_runtime::place_assistant(app, side, width, collapsed).map_err(solidcraft_engine::panels::commands::error_text)?;
    }
    if let Some(path) = p.get("attach").and_then(Value::as_str) {
        attach_path(app, path)?;
    }
    if let Some(n) = p.get("remove_file").and_then(Value::as_u64) {
        let n = usize::try_from(n).ok().filter(|n| *n < app.agent_chat.attachments.len()).ok_or("no such file on the next message")?;
        app.agent_chat.attachments.remove(n);
    }
    if let Some(a) = p.get("attach_view").and_then(Value::as_bool) {
        app.agent_chat.attach_view = a;
    }
    if let Some(a) = p.get("attach_selection").and_then(Value::as_bool) {
        *app.agent_chat.attach_selection = a;
    }
    if p.get("pick").and_then(Value::as_bool) == Some(true) {
        start_pick(app, p.get("pick_at").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()));
    }
    if let Some(pick) = p.get("picker").and_then(Value::as_bool) {
        app.agent_chat.picking = Some(pick);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if p.get("refresh").and_then(Value::as_bool) == Some(true) {
            refresh(app, ctx);
        }
        if p.get("stop").and_then(Value::as_bool) == Some(true) {
            disconnect(app);
        }
        if p.get("connect").and_then(Value::as_bool) == Some(true) {
            connect(app, ctx);
        }
    }
    if p.get("send_input").and_then(Value::as_bool) == Some(true) {
        // What Enter does: the box's text, with its picks, goes.
        let text = std::mem::take(&mut app.agent_chat.input).trim_end_matches('\n').to_string();
        send(app, ctx, text);
    }
    if let Some(text) = p.get("send").and_then(Value::as_str) {
        send(app, ctx, text.to_string());
    }
    if let Some(o) = p.get("permission").and_then(Value::as_str) {
        let Some(n) = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Permission { answer: None, .. })) else {
            return Err("no permission request is waiting".into());
        };
        answer_permission(app, n, (o != "cancel").then_some(o));
    }
    if let Some(a) = p.get("approve") {
        let Some(id) = app.agent_chat.held.first().map(|h| h.id) else { return Err("no request is waiting for approval".into()) };
        match (a.as_bool(), a.as_str()) {
            (Some(allow), _) => approve(app, id, allow),
            (_, Some("always")) => approve_always(app, id),
            _ => return Err("approve must be true, false or \"always\"".into()),
        }
    }
    if p.get("cancel").and_then(Value::as_bool) == Some(true) {
        cancel(app);
    }
    if p.get("new_chat").and_then(Value::as_bool) == Some(true) {
        new_chat(app);
    }
    if p.get("send_now").and_then(Value::as_bool) == Some(true) {
        send_now(app, ctx);
    }
    if let Some(n) = p.get("remove_pending").and_then(Value::as_u64) {
        remove_pending(app, n as usize);
    }
    if p.get("undo").and_then(Value::as_bool) == Some(true) {
        let Some(n) = app.agent_chat.items.iter().rposition(|i| matches!(i, Item::Changes { .. })) else { return Err("no changes to undo".into()) };
        undo_changes(app, n);
    }
    Ok(status(app))
}

pub fn status(app: &SolveApp) -> Value {
    let c = &app.agent_chat;
    let items: Vec<Value> = c
        .items
        .iter()
        .map(|i| match i {
            Item::User { text, image, pictures, context, files, quotes } => {
                json!({"user": text, "image": image, "pictures": pictures.len(), "files": files, "quotes": quotes.iter().map(|q| json!({"id": q.id, "label": q.label, "fullText": q.full_text})).collect::<Vec<_>>(), "context": context.items.iter().map(|i| json!({"label": i.label, "detail": i.detail})).collect::<Vec<_>>(), "context_omitted": context.omitted})
            }
            Item::Agent { thought, text } => json!({"agent": text, "thought": thought}),
            Item::Tool { id, title, kind, status, input, output } => {
                json!({"tool": id, "title": title, "kind": kind, "status": status.map(|s| format!("{s:?}")), "input": input, "output": output})
            }
            Item::Plan(p) => json!({"plan": p}),
            Item::Permission { title, options, answer, plan, .. } => {
                json!({"permission": title, "options": options.iter().map(|o| json!({"id": o.id, "name": o.name, "kind": o.kind})).collect::<Vec<_>>(), "answer": answer, "plan": plan})
            }
            Item::Approval { title, answer, .. } => json!({"approval": title, "answer": answer}),
            Item::Changes { steps, summary, features, undone, .. } => {
                json!({"changes": steps, "summary": summary, "features": features.len(), "undone": undone})
            }
            Item::Notice { text, error, .. } => json!({"notice": text, "error": error}),
        })
        .collect();
    #[cfg(not(target_arch = "wasm32"))]
    let detection = c.detection.as_ref().map(|d| {
        json!({
            "found": d.found.iter().map(|f| json!({"id": f.id, "name": f.name, "argv": f.argv, "version": f.version, "login": f.login.id(), "problem": f.problem})).collect::<Vec<_>>(),
            "missing": d.missing.iter().map(|m| json!({"id": m.id, "install": m.install})).collect::<Vec<_>>(),
            "ms": d.took_ms,
        })
    });
    #[cfg(target_arch = "wasm32")]
    let detection: Option<Value> = None;
    let pid = c.backend.as_ref().and_then(|b| b.pid());
    let mut state = json!({
        "features": app.preferences.ai_features,
        "configOptions": c.config_options,
        "configPending": c.config_pending,
        "toolbarButton": app.preferences.ai_toolbar_button,
        "connectAtStart": app.preferences.agent_connect_at_start,
        "openAtStart": app.preferences.agent_chat_open_at_start,
        "lastAgent": app.preferences.agent_last,
        "permissions": app.preferences.ai_permissions.id(),
        "agents": agents::entries(app).iter().map(|e| json!({"id": e.id, "name": e.name, "kind": e.kind.id(), "found": e.found, "version": e.version, "login": e.login, "problem": e.problem, "request_timeout_s": e.kind.is_api().then_some(e.request_timeout_s)})).collect::<Vec<_>>(),
        "currentAgent": agents::current(app).map(|e| e.id),
        "models": c.models.iter().map(|m| json!({"id": m.id, "name": m.name, "description": m.description})).collect::<Vec<_>>(),
        "model": c.model,
        "providers": model_providers(app).iter().map(|(name, count)| json!({"name": name, "count": count})).collect::<Vec<_>>(),
        "provider": shown_provider(app),
        "modelWarning": settings::model_warning(app),
        "modes": c.modes.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        "mode": c.mode,
        "open": c.open,
        "popped": app.preferences.agent_chat_popped,
        "window": app.preferences.agent_chat_window,
        "state": c.state().id(),
        "agent": c.agent,
        "images": c.images,
        "documents": c.documents,
        "authStatus": c.auth_status,
        "authMethods": c.auth.iter().map(|m| json!({"id": m.id, "name": m.name, "kind": match &m.kind { acp::AuthKind::Agent => "agent", acp::AuthKind::Terminal { .. } => "terminal", acp::AuthKind::EnvVar { .. } => "env_var" }})).collect::<Vec<_>>(),
        "toolsPort": c.tools_port,
        "pid": pid,
        "waiting": c.waiting(),
        "pending": c.pending.iter().map(|p| json!({"text": p.text, "image": p.image, "context": p.context.total(), "files": p.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "attachments": c.attachments.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
        "loading": c.loading.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
        "stopped": c.stopped,
        "turn": c.turn.as_ref().map(|t| json!({"changes": t.changes, "requests": t.requests})),
        "turnWarning": c.turn_warning,
        "detection": detection,
        "items": items,
    });
    // Added apart: `json!` has reached the compiler's recursion limit above.
    if let Some(state) = state.as_object_mut() {
        state.insert("modelsNote".into(), json!(c.models_note));
        state.insert("customModels".into(), json!(custom_models_accepted(app)));
        state.insert("instructions".into(), json!(app.preferences.agent_instructions));
        state.insert("sharedSession".into(), json!(app.preferences.agent_shared_session));
        // What the box holds, and what the pill marks in it stand for.
        state.insert("input".into(), json!(c.input));
        state.insert("pills".into(), Value::Array(c.pills.iter().map(|p| json!({"id": p.id, "label": p.label, "items": p.context.items.iter().map(|i| json!({"label": i.label, "detail": i.detail})).collect::<Vec<_>>()})).collect::<Vec<_>>()));
        state.insert(
            "quotes".into(),
            Value::Array(c.quotes.iter().map(|q| json!({"id": q.id, "label": q.label, "fullText": q.full_text})).collect::<Vec<_>>()),
        );
        // The same items as one list, as `picked` gave them before the pills (for scripts that read it).
        let picked: Vec<Value> = c.pills.iter().flat_map(|p| &p.context.items).map(|i| json!({"label": i.label, "detail": i.detail})).collect();
        state.insert("picked".into(), Value::Array(picked));
        state.insert(
            "usage".into(),
            c.usage.map_or(Value::Null, |u| {
                json!({
                    "inputTokens": u.input_tokens,
                    "outputTokens": u.output_tokens,
                    "contextWindow": u.context_window,
                })
            }),
        );
    }
    state
}

#[cfg(not(target_arch = "wasm32"))]
const PERSIST_DEBOUNCE_MS: f64 = 1_500.0;

#[cfg(not(target_arch = "wasm32"))]
fn store_for(app: &SolveApp) -> Option<store::Store> {
    store::Store::from_override(app.agent_chat.store_root.as_deref())
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_unsaved_key(store: &store::Store, autosave_id: Option<&str>, chat: &mut AgentChat, allocate: bool) -> Option<store::StoreKey> {
    if let Some(id) = autosave_id {
        if let Some(prev) = chat.fallback_unsaved_id.as_deref()
            && prev != id
            && let Err(e) = store.move_unsaved(prev, id)
        {
            log::warn!("agent_chat store: migrate fallback unsaved {prev} -> {id} failed: {e}");
            return store::StoreKey::unsaved(prev);
        }
        // Keep `fallback_unsaved_id` synced with the active autosaver id so clean-design autosave
        // cleanup never loses or orphans this tab's unsaved chat bucket.
        chat.fallback_unsaved_id = Some(id.to_string());
        return store::StoreKey::unsaved(id);
    }
    if let Some(id) = chat.fallback_unsaved_id.as_deref() {
        return store::StoreKey::unsaved(id);
    }
    if !allocate {
        return None;
    }
    let id = store::new_conversation_id();
    let key = store::StoreKey::unsaved(&id);
    chat.fallback_unsaved_id = Some(id);
    key
}

#[cfg(not(target_arch = "wasm32"))]
fn store_key_for_active_mut(store: &store::Store, app: &mut SolveApp, allocate: bool) -> Option<store::StoreKey> {
    if app.preferences.agent_shared_session {
        return Some(store::StoreKey::Shared);
    }
    if let Some(path) = app.session.path.as_deref() {
        return store::StoreKey::design(path);
    }
    let autosave_id = app.autosave.as_ref().and_then(|a| a.active.as_ref()).map(|s| s.id.clone());
    resolve_unsaved_key(store, autosave_id.as_deref(), &mut app.agent_chat, allocate)
}

#[cfg(not(target_arch = "wasm32"))]
fn store_key_for_slot_mut(store: &store::Store, slot: &mut crate::documents::DocSlot, allocate: bool) -> Option<store::StoreKey> {
    if let Some(path) = slot.session.path.as_deref() {
        return store::StoreKey::design(path);
    }
    let autosave_id = slot.autosave.as_ref().map(|s| s.id.clone());
    resolve_unsaved_key(store, autosave_id.as_deref(), &mut slot.agent_chat, allocate)
}

#[cfg(not(target_arch = "wasm32"))]
fn chat_has_persistable_content(chat: &AgentChat) -> bool {
    !chat.items.is_empty()
        || !chat.input.trim().is_empty()
        || !chat.pending.is_empty()
        || !chat.quotes.is_empty()
        || chat.attach_view
        || !chat.attach_selection.0
}

#[cfg(not(target_arch = "wasm32"))]
fn draft_hash(chat: &AgentChat) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    feed(chat.input.as_bytes());
    feed(&[u8::from(chat.attach_view), u8::from(chat.attach_selection.0)]);
    for q in &chat.quotes {
        feed(&q.id.to_le_bytes());
        feed(q.label.as_bytes());
        feed(q.full_text.as_bytes());
    }
    for p in &chat.pending {
        feed(p.text.as_bytes());
        feed(&[u8::from(p.image)]);
        feed(&p.context.omitted.to_le_bytes());
        for entry in &p.context.items {
            feed(entry.label.as_bytes());
            feed(entry.detail.as_bytes());
            feed(&entry.group.to_le_bytes());
            feed(&[u8::from(entry.attached)]);
            for name in &entry.names {
                feed(name.as_bytes());
            }
        }
        for (gid, gname) in &p.context.groups {
            feed(&gid.to_le_bytes());
            feed(gname.as_bytes());
        }
        for q in &p.quotes {
            feed(&q.id.to_le_bytes());
            feed(q.label.as_bytes());
            feed(q.full_text.as_bytes());
        }
    }
    h
}

#[cfg(not(target_arch = "wasm32"))]
fn snapshot_draft(chat: &AgentChat) -> store::StoredDraft {
    let pending_messages: Vec<store::StoredPending> = chat
        .pending
        .iter()
        .map(|p| store::StoredPending {
            text: p.text.clone(),
            image: p.image,
            context: store::StoredContext::from_context(&p.context),
            quotes: p.quotes.iter().map(store::StoredQuotePill::from).collect(),
        })
        .collect();
    store::StoredDraft {
        input: chat.input.clone(),
        attach_view: chat.attach_view,
        attach_selection: chat.attach_selection.0,
        quotes: chat.quotes.iter().map(store::StoredQuotePill::from).collect(),
        pending_texts: Vec::new(),
        pending_messages,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn snapshot_chat(chat: &AgentChat) -> store::ConversationSnapshot {
    let now = store::unix_ms_now();
    let id = if chat.conv_id.is_empty() { store::new_conversation_id() } else { chat.conv_id.clone() };
    let created_at = if chat.conv_created_at == 0 { now } else { chat.conv_created_at };
    let mut config_choices = chat.saved_config_choices.clone();
    if let Some(options) = &chat.config_options {
        config_choices.clear();
        for opt in options {
            if !opt.id.is_empty() && !opt.current_value.is_empty() {
                config_choices.insert(opt.id.clone(), opt.current_value.clone());
            }
        }
    }
    let agent_id = chat.agent_id.clone().or_else(|| (!chat.running_id.is_empty()).then(|| chat.running_id.clone()));
    let draft = snapshot_draft(chat);
    // Do not persist a fresh fallback session's `session_id` until the transcript/plan handoff has
    // actually been sent to it; otherwise closing before the first prompt would reload an empty
    // session natively on the next launch without seeding context.
    let session_seeded = !chat.pending_resume_seed && !chat.pending_fallback_on_ready;
    store::ConversationSnapshot {
        id,
        expected_active: chat.disk_stamp.clone(),
        created_at,
        updated_at: now,
        agent_id,
        model: chat.model.clone(),
        mode: chat.mode.clone(),
        config_choices,
        session_id: if session_seeded { chat.saved_session_id.clone() } else { None },
        session_cwd: if session_seeded { chat.saved_session_cwd.clone() } else { None },
        session_agent_id: if session_seeded { chat.saved_session_agent_id.clone() } else { None },
        agent_base_url: chat.saved_agent_base_url.clone(),
        design_fingerprint: chat.saved_fingerprint.clone(),
        items: chat.items.clone(),
        times: chat.times.clone(),
        draft,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn apply_loaded_chat(chat: &mut AgentChat, loaded: store::LoadedConversation) {
    chat.items = loaded.items;
    chat.times = loaded.times;
    chat.evicted_items = 0;
    chat.conv_id = loaded.id;
    chat.disk_stamp = Some(loaded.disk_stamp);
    chat.conv_created_at = loaded.created_at;
    if loaded.agent_id.is_some() {
        chat.agent_id = loaded.agent_id;
    }
    if !loaded.model.is_empty() {
        chat.model = loaded.model;
    }
    if !loaded.mode.is_empty() {
        chat.mode = loaded.mode;
    }
    chat.saved_session_id = loaded.session_id;
    chat.saved_session_agent_id =
        if chat.saved_session_id.is_some() || !chat.items.is_empty() { loaded.session_agent_id.or_else(|| chat.agent_id.clone()) } else { None };
    chat.saved_session_cwd = loaded.session_cwd;
    chat.saved_agent_base_url = loaded.agent_base_url;
    chat.saved_fingerprint = loaded.design_fingerprint;
    chat.saved_config_choices = loaded.config_choices;
    chat.pending_resume_seed = false;
    chat.pending_fallback_on_ready = false;
    chat.pending_api_endpoint_notice = None;
    chat.awaiting_first_resumed_turn = !chat.items.is_empty();
    chat.check_stale_design = !chat.items.is_empty() && chat.saved_fingerprint.is_some();
    chat.input = loaded.draft.input;
    chat.input_chars = chat.input.chars().count();
    chat.attach_view = loaded.draft.attach_view;
    chat.attach_selection = OnByDefault(loaded.draft.attach_selection);
    chat.quotes = loaded.draft.quotes.into_iter().map(QuotePill::from).collect();
    chat.next_quote = chat.quotes.iter().map(|q| q.id).max().unwrap_or(0);
    if !loaded.draft.pending_messages.is_empty() {
        chat.pending = loaded
            .draft
            .pending_messages
            .into_iter()
            .map(|p| Pending {
                text: p.text,
                image: p.image,
                context: p.context.into_context(),
                files: Vec::new(),
                quotes: p.quotes.into_iter().map(QuotePill::from).collect(),
                request: None,
                from_control: false,
                control_tab: None,
            })
            .collect();
    } else {
        chat.pending = loaded
            .draft
            .pending_texts
            .into_iter()
            .map(|text| Pending {
                text,
                image: false,
                context: Context::default(),
                files: Vec::new(),
                quotes: Vec::new(),
                request: None,
                from_control: false,
                control_tab: None,
            })
            .collect();
    }
    chat.next_quote = chat.pending.iter().flat_map(|p| p.quotes.iter().map(|q| q.id)).chain(std::iter::once(chat.next_quote)).max().unwrap_or(0);
    // Retire any outgoing queued prompt or retry state from the previous conversation so a later
    // Connect cannot dispatch it into the restored chat.
    chat.queued = None;
    chat.pending_edit = None;
    chat.last = None;
    chat.unfinished = None;
    chat.steering = false;
    chat.ended = None;
    chat.discard_end = false;
    chat.stopped = !chat.pending.is_empty();
    // Security invariant (#16458): restored chats never carry over file-read permissions.
    chat.by_path.clear();
    chat.attachments.clear();
    chat.loading.clear();
    chat.gallery = None;
    chat.model_changes_shown = None;
    chat.all_selected = false;
    chat.chips_version += 1;
    chat.restored_from_store = !chat.items.is_empty();
    chat.has_saved_on_disk = chat_has_persistable_content(chat);
    chat.discarding_for_close = false;
    chat.persist_dirty = false;
    chat.persist_failures = 0;
    chat.last_persisted_at = Some(crate::now_ms());
    chat.persisted_draft_hash = draft_hash(chat);
}

#[cfg(not(target_arch = "wasm32"))]
fn persist_backoff_ms(chat: &AgentChat) -> f64 {
    let shift = chat.persist_failures.min(5);
    PERSIST_DEBOUNCE_MS * f64::from(1u32 << shift)
}

#[cfg(not(target_arch = "wasm32"))]
fn record_persist_failure(chat: &mut AgentChat) {
    chat.last_persisted_at = Some(crate::now_ms());
    chat.persist_failures = chat.persist_failures.saturating_add(1);
}

#[cfg(not(target_arch = "wasm32"))]
fn record_persist_success(chat: &mut AgentChat, cur_draft: u64, clear_transcript_dirty: bool) {
    if clear_transcript_dirty {
        chat.persist_dirty = false;
    }
    chat.last_persisted_at = Some(crate::now_ms());
    chat.persist_failures = 0;
    chat.persisted_draft_hash = cur_draft;
}

#[cfg(not(target_arch = "wasm32"))]
fn persist_draft_only(store: &store::Store, key: &store::StoreKey, chat: &mut AgentChat) -> Result<(), String> {
    if chat.discarding_for_close {
        return Ok(());
    }
    let cur_draft = draft_hash(chat);
    if cur_draft == chat.persisted_draft_hash {
        return Ok(());
    }
    if !chat_has_persistable_content(chat) {
        if chat.has_saved_on_disk {
            if let Err(e) = store.clear_active_draft(key, chat.disk_stamp.as_ref()) {
                log::warn!("agent_chat store: clear draft failed: {e}");
                record_persist_failure(chat);
                return Err(e);
            }
            chat.has_saved_on_disk = false;
            chat.disk_stamp = None;
            record_persist_success(chat, cur_draft, true);
        }
        return Ok(());
    }
    if chat.has_saved_on_disk {
        let draft = snapshot_draft(chat);
        match store.save_active_draft_only(key, chat.disk_stamp.as_ref(), &draft) {
            Ok(true) => {
                record_persist_success(chat, cur_draft, false);
                return Ok(());
            }
            Ok(false) => {}
            Err(e) => {
                log::warn!("agent_chat store: draft save failed: {e}");
                record_persist_failure(chat);
                return Err(e);
            }
        }
    }
    // Initial draft-only folder (no `active/` on disk yet): if a turn is streaming, wait for turn
    // end / close instead of rewriting a live transcript on the UI timer.
    if chat.has_active_turn() {
        return Ok(());
    }
    persist_chat(store, key, chat)
}

#[cfg(not(target_arch = "wasm32"))]
fn persist_chat(store: &store::Store, key: &store::StoreKey, chat: &mut AgentChat) -> Result<(), String> {
    if chat.discarding_for_close {
        return Ok(());
    }
    let cur_draft = draft_hash(chat);
    let dirty = chat.persist_dirty || cur_draft != chat.persisted_draft_hash;
    // Never overwrite disk from a second untouched instance that made no local edits.
    if chat.has_saved_on_disk && !dirty {
        return Ok(());
    }
    if !chat_has_persistable_content(chat) {
        if chat.has_saved_on_disk {
            if let Err(e) = store.clear_active_draft(key, chat.disk_stamp.as_ref()) {
                log::warn!("agent_chat store: clear draft failed: {e}");
                record_persist_failure(chat);
                return Err(e);
            }
            chat.has_saved_on_disk = false;
            chat.disk_stamp = None;
            record_persist_success(chat, cur_draft, true);
        }
        return Ok(());
    }
    // If only the composer draft changed on an already-saved conversation, update `draft.json`
    // in place instead of re-encoding the transcript and rewriting assets.
    if chat.has_saved_on_disk && !chat.persist_dirty {
        let draft = snapshot_draft(chat);
        match store.save_active_draft_only(key, chat.disk_stamp.as_ref(), &draft) {
            Ok(true) => {
                record_persist_success(chat, cur_draft, false);
                return Ok(());
            }
            Ok(false) => {}
            Err(e) => {
                log::warn!("agent_chat store: draft save failed: {e}");
                record_persist_failure(chat);
                return Err(e);
            }
        }
    }
    if chat.conv_id.is_empty() {
        chat.conv_id = store::new_conversation_id();
        chat.conv_created_at = store::unix_ms_now();
    }
    let snapshot = snapshot_chat(chat);
    match store.save_active(key, &snapshot) {
        Ok(stamp) => {
            if let Some(stamp) = stamp {
                chat.conv_id = stamp.id.clone();
                chat.disk_stamp = Some(stamp);
            }
        }
        Err(e) => {
            log::warn!("agent_chat store: save failed: {e}");
            record_persist_failure(chat);
            return Err(e);
        }
    }
    chat.has_saved_on_disk = true;
    record_persist_success(chat, cur_draft, true);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn persist_background_debounced(app: &mut SolveApp) {
    let Some(store) = store_for(app) else { return };
    let now = crate::now_ms();
    for slot in app.docs.background_mut() {
        let cur_draft = draft_hash(&slot.agent_chat);
        let draft_dirty = cur_draft != slot.agent_chat.persisted_draft_hash;
        let needs_full = !slot.agent_chat.has_active_turn() && slot.agent_chat.persist_dirty;
        if !draft_dirty && !needs_full {
            continue;
        }
        let wait_ms = persist_backoff_ms(&slot.agent_chat);
        if slot.agent_chat.last_persisted_at.is_some_and(|last| now - last < wait_ms) {
            continue;
        }
        let allocate = chat_has_persistable_content(&slot.agent_chat);
        if let Some(key) = store_key_for_slot_mut(&store, slot, allocate) {
            if needs_full {
                let _ = persist_chat(&store, &key, &mut slot.agent_chat);
            } else {
                let _ = persist_draft_only(&store, &key, &mut slot.agent_chat);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn persist_active_now(app: &mut SolveApp) {
    let Some(store) = store_for(app) else { return };
    let allocate = chat_has_persistable_content(&app.agent_chat);
    let Some(key) = store_key_for_active_mut(&store, app, allocate) else { return };
    let _ = persist_chat(&store, &key, &mut app.agent_chat);
}

#[cfg(not(target_arch = "wasm32"))]
fn persist_active_debounced(app: &mut SolveApp) {
    let Some(store) = store_for(app) else { return };
    let cur_draft_hash = draft_hash(&app.agent_chat);
    let draft_dirty = cur_draft_hash != app.agent_chat.persisted_draft_hash;
    // Never rewrite the full transcript on the 1.5 s UI timer while a turn is actively streaming;
    // the transcript is persisted when the turn starts, ends, or the tab switches/closes.
    let needs_full = !app.agent_chat.has_active_turn() && app.agent_chat.persist_dirty;
    if !draft_dirty && !needs_full {
        return;
    }
    let now = crate::now_ms();
    let wait_ms = persist_backoff_ms(&app.agent_chat);
    if app.agent_chat.last_persisted_at.is_some_and(|last| now - last < wait_ms) {
        return;
    }
    let allocate = chat_has_persistable_content(&app.agent_chat);
    let Some(key) = store_key_for_active_mut(&store, app, allocate) else { return };
    if needs_full {
        let _ = persist_chat(&store, &key, &mut app.agent_chat);
    } else {
        let _ = persist_draft_only(&store, &key, &mut app.agent_chat);
    }
}

/// Flush one conversation explicitly using a known path / unsaved recovery id (used by `recovery_ui::close`
/// after `app.autosave` has been taken out of `SolveApp`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn flush_chat_with_key(
    store_root: Option<&std::path::Path>,
    shared: bool,
    path: Option<&str>,
    unsaved_id: Option<&str>,
    chat: &mut AgentChat,
) {
    let Some(store) = store::Store::from_override(store_root) else { return };
    let key = if shared {
        Some(store::StoreKey::Shared)
    } else if let Some(path) = path {
        store::StoreKey::design(path)
    } else {
        resolve_unsaved_key(&store, unsaved_id, chat, chat_has_persistable_content(chat))
    };
    if let Some(key) = key {
        let _ = persist_chat(&store, &key, chat);
    }
}

/// Flush the active conversation and every background tab's conversation to disk immediately.
/// Called before tab switches, shutdown/updates, and recovery close so nothing is lost.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn flush_all_chats(app: &mut SolveApp) {
    let Some(store) = store_for(app) else { return };
    let allocate_active = chat_has_persistable_content(&app.agent_chat);
    if let Some(key) = store_key_for_active_mut(&store, app, allocate_active) {
        let _ = persist_chat(&store, &key, &mut app.agent_chat);
    }
    if !app.preferences.agent_shared_session {
        for slot in app.docs.background_mut() {
            let allocate = chat_has_persistable_content(&slot.agent_chat);
            if let Some(key) = store_key_for_slot_mut(&store, slot, allocate) {
                let _ = persist_chat(&store, &key, &mut slot.agent_chat);
            }
        }
    }
}

/// Handle toggling Settings -> AI -> "Keep one chat across design tabs": flush the outgoing
/// conversation under its previous bucket first, then switch to the new mode's saved conversation
/// so active content is never silently redirected into the other bucket. If persisting fails,
/// revert the preference and keep the outgoing conversation intact.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_shared_session_changed(app: &mut SolveApp, was_shared: bool) {
    if let Some(store) = store_for(app) {
        let allocate = chat_has_persistable_content(&app.agent_chat);
        let prev_key = if was_shared {
            Some(store::StoreKey::Shared)
        } else if let Some(path) = app.session.path.as_deref() {
            store::StoreKey::design(path)
        } else {
            let autosave_id = app.autosave.as_ref().and_then(|a| a.active.as_ref()).map(|s| s.id.clone());
            resolve_unsaved_key(&store, autosave_id.as_deref(), &mut app.agent_chat, allocate)
        };
        if let Some(key) = prev_key
            && let Err(e) = persist_chat(&store, &key, &mut app.agent_chat)
        {
            app.preferences.agent_shared_session = was_shared;
            app.agent_chat.notice(solidcraft_ui_text::format("ui.agent_chat_archive_failed", &[("error", &e)]), true);
            return;
        }
        if !was_shared {
            for slot in app.docs.background_mut() {
                let bg_alloc = chat_has_persistable_content(&slot.agent_chat);
                if let Some(key) = store_key_for_slot_mut(&store, slot, bg_alloc)
                    && let Err(e) = persist_chat(&store, &key, &mut slot.agent_chat)
                {
                    app.preferences.agent_shared_session = was_shared;
                    app.agent_chat.notice(solidcraft_ui_text::format("ui.agent_chat_archive_failed", &[("error", &e)]), true);
                    return;
                }
            }
        }
    }
    let preserved_unsaved_id = app.agent_chat.fallback_unsaved_id.clone();
    disconnect(app);
    app.docs.parked_agent_chat = None;
    reset_empty_in_place(app);
    // Keep the unsaved design's fallback bucket identity across shared-session toggles, and clear
    // the outgoing composer (already flushed to its original bucket) so `restore_for_active` loads
    // the destination bucket cleanly without overwriting it with the outgoing draft.
    app.agent_chat.fallback_unsaved_id = preserved_unsaved_id;
    app.agent_chat.input.clear();
    app.agent_chat.input_chars = 0;
    app.agent_chat.quotes.clear();
    app.agent_chat.attach_view = false;
    app.agent_chat.attach_selection = OnByDefault(true);
    app.agent_chat.persisted_draft_hash = draft_hash(&app.agent_chat);
    restore_for_active(app);
}

#[cfg(not(target_arch = "wasm32"))]
fn archive_active_before_clear(app: &mut SolveApp) -> Result<(), String> {
    let Some(store) = store_for(app) else { return Ok(()) };
    let allocate = !app.agent_chat.items.is_empty();
    let Some(key) = store_key_for_active_mut(&store, app, allocate) else { return Ok(()) };
    let snapshot = snapshot_chat(&app.agent_chat);
    store.archive_active(&key, &snapshot).map(|_| ())
}

#[cfg(not(target_arch = "wasm32"))]
fn chat_is_fresh_for_restore(chat: &AgentChat) -> bool {
    chat.items.is_empty() && chat.input.is_empty() && chat.pending.is_empty() && !chat.has_active_turn()
}

/// Apply a restored conversation onto `chat`, disconnecting any idle blank-tab backend first so
/// the next prompt reconnects through the restored conversation's own resume path.
#[cfg(not(target_arch = "wasm32"))]
fn hydrate_restored_chat(chat: &mut AgentChat, session: &mut solidcraft_engine::Session, loaded: store::LoadedConversation) {
    if !loaded.items.is_empty() && chat.backend.is_some() {
        chat.disconnect_document(session, false);
    }
    apply_loaded_chat(chat, loaded);
}

/// Restore persisted conversation for the active tab (or shared session) when starting up.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn restore_for_active(app: &mut SolveApp) {
    if !chat_is_fresh_for_restore(&app.agent_chat) {
        return;
    }
    let Some(store) = store_for(app) else { return };
    let Some(key) = store_key_for_active_mut(&store, app, false) else { return };
    match store.load_active(&key) {
        Ok(Some(loaded)) => hydrate_restored_chat(&mut app.agent_chat, &mut app.session, loaded),
        Ok(None) => {}
        Err(e) => log::warn!("agent_chat store: restore active failed: {e}"),
    }
}

/// Restore persisted conversation for a design that just finished opening (active or background tab).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn restore_for_path(app: &mut SolveApp, path: &str) {
    if app.preferences.agent_shared_session {
        return;
    }
    let Some(store) = store_for(app) else { return };
    let Some(key) = store::StoreKey::design(path) else { return };
    if app.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, path)) {
        if chat_is_fresh_for_restore(&app.agent_chat) {
            match store.load_active(&key) {
                Ok(Some(loaded)) => hydrate_restored_chat(&mut app.agent_chat, &mut app.session, loaded),
                Ok(None) => {}
                Err(e) => log::warn!("agent_chat store: restore design failed: {e}"),
            }
        }
        return;
    }
    for slot in app.docs.background_mut() {
        if slot.session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, path)) {
            if chat_is_fresh_for_restore(&slot.agent_chat) {
                match store.load_active(&key) {
                    Ok(Some(loaded)) => hydrate_restored_chat(&mut slot.agent_chat, &mut slot.session, loaded),
                    Ok(None) => {}
                    Err(e) => log::warn!("agent_chat store: restore background design failed: {e}"),
                }
            }
            return;
        }
    }
}

/// A crashed/restarted design was recovered from `old_id` into `uid` (now autosaved under `new_id`).
/// Returns `true` when the chat bucket transfer succeeded (or was unnecessary), so recovery only
/// retires the old recovery entry after its chat has been preserved.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_design_recovered(app: &mut SolveApp, uid: u64, old_id: &str, new_id: Option<&str>) -> bool {
    if app.preferences.agent_shared_session {
        return true;
    }
    let Some(store) = store_for(app) else { return true };
    let active_match = app.session.uid == uid;
    let design_path = if active_match { app.session.path.clone() } else { app.docs.background().find(|s| s.uid == uid).and_then(|s| s.path.clone()) };
    let key = if let Some(path) = design_path.as_deref() {
        if let Err(e) = store.promote_unsaved(old_id, path) {
            log::warn!("agent_chat store: promote recovered unsaved {old_id} failed: {e}");
            return false;
        }
        store::StoreKey::design(path)
    } else if let Some(new_id) = new_id {
        if let Err(e) = store.move_unsaved(old_id, new_id) {
            log::warn!("agent_chat store: move unsaved {old_id} -> {new_id} failed: {e}");
            return false;
        }
        store::StoreKey::unsaved(new_id)
    } else {
        store::StoreKey::unsaved(old_id)
    };
    let Some(key) = key else { return true };
    if active_match {
        if design_path.is_none() {
            app.agent_chat.fallback_unsaved_id = Some(new_id.unwrap_or(old_id).to_string());
        }
        if chat_is_fresh_for_restore(&app.agent_chat)
            && let Ok(Some(loaded)) = store.load_active(&key)
        {
            hydrate_restored_chat(&mut app.agent_chat, &mut app.session, loaded);
        }
    } else if let Some(slot) = app.docs.background_slot_mut(uid) {
        if design_path.is_none() {
            slot.agent_chat.fallback_unsaved_id = Some(new_id.unwrap_or(old_id).to_string());
        }
        if chat_is_fresh_for_restore(&slot.agent_chat)
            && let Ok(Some(loaded)) = store.load_active(&key)
        {
            hydrate_restored_chat(&mut slot.agent_chat, &mut slot.session, loaded);
        }
    }
    true
}

#[cfg(not(target_arch = "wasm32"))]
fn save_as_chat(store: &store::Store, old_key: &store::StoreKey, new_key: &store::StoreKey, chat: &mut AgentChat) {
    if store.owns_or_absent_active(old_key, chat.disk_stamp.as_ref()) {
        let _ = persist_chat(store, old_key, chat);
        match store.copy_active_detaching_source_session(old_key, chat.disk_stamp.as_ref(), new_key) {
            Ok(true) => {
                chat.disk_stamp = store.active_stamp(new_key);
                chat.has_saved_on_disk = chat.disk_stamp.is_some();
                return;
            }
            Ok(false) => {}
            Err(e) => {
                log::warn!("agent_chat store: Save As copy failed: {e}");
                return;
            }
        }
    }
    // Another window owns `old_key/active/` (or `old_key` had no active folder on disk): leave
    // `old_key` untouched and persist this window's own conversation directly to `new_key`.
    chat.disk_stamp = None;
    if chat_has_persistable_content(chat) {
        chat.persist_dirty = true;
        let _ = persist_chat(store, new_key, chat);
    }
}

/// A design finished saving (`file.save`, `file.save_as`, or `file.save_all`).
/// - Save As (`v1.sc` -> `v2.sc`): copies the active conversation to `v2.sc`, keeping `v1.sc` and its archives intact.
/// - First save of an unsaved design: promotes `unsaved/<id>/` (active + archives) to `designs/<new-key>/`.
/// - Normal save: flushes the active conversation to `designs/<path-key>/`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_design_saved(app: &mut SolveApp, document_id: &str, new_path: Option<&str>, previous_path: Option<&str>) {
    let Some(store) = store_for(app) else { return };
    if app.preferences.agent_shared_session {
        let _ = persist_chat(&store, &store::StoreKey::Shared, &mut app.agent_chat);
        return;
    }
    let Some(new_path) = new_path else { return };
    let Some(new_key) = store::StoreKey::design(new_path) else { return };
    let is_save_as = previous_path.is_some_and(|old| !crate::documents::same_path(old, new_path));

    if app.session.document_id == document_id {
        if is_save_as && let Some(old_key) = previous_path.and_then(store::StoreKey::design) {
            save_as_chat(&store, &old_key, &new_key, &mut app.agent_chat);
        } else if previous_path.is_none() {
            let unsaved_id =
                app.autosave.as_ref().and_then(|a| a.active.as_ref()).map(|s| s.id.clone()).or_else(|| app.agent_chat.fallback_unsaved_id.take());
            if let Some(unsaved_id) = unsaved_id
                && let Err(e) = store.promote_unsaved(&unsaved_id, new_path)
            {
                log::warn!("agent_chat store: promote unsaved failed: {e}");
            }
            if let Some(fallback) = app.agent_chat.fallback_unsaved_id.take() {
                let _ = store.promote_unsaved(&fallback, new_path);
            }
            let _ = persist_chat(&store, &new_key, &mut app.agent_chat);
        } else {
            let _ = persist_chat(&store, &new_key, &mut app.agent_chat);
        }
        return;
    }

    for slot in app.docs.background_mut() {
        if slot.session.document_id == document_id {
            if is_save_as && let Some(old_key) = previous_path.and_then(store::StoreKey::design) {
                save_as_chat(&store, &old_key, &new_key, &mut slot.agent_chat);
            } else if previous_path.is_none() {
                let unsaved_id = slot.autosave.as_ref().map(|s| s.id.clone()).or_else(|| slot.agent_chat.fallback_unsaved_id.take());
                if let Some(unsaved_id) = unsaved_id
                    && let Err(e) = store.promote_unsaved(&unsaved_id, new_path)
                {
                    log::warn!("agent_chat store: promote background unsaved failed: {e}");
                }
                if let Some(fallback) = slot.agent_chat.fallback_unsaved_id.take() {
                    let _ = store.promote_unsaved(&fallback, new_path);
                }
                let _ = persist_chat(&store, &new_key, &mut slot.agent_chat);
            } else {
                let _ = persist_chat(&store, &new_key, &mut slot.agent_chat);
            }
            return;
        }
    }
}

/// Host renamed a design file: move its conversation folder to the new path key.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_file_renamed(app: &mut SolveApp, old_path: &str, new_path: &str) {
    let Some(store) = store_for(app) else { return };
    if let Err(e) = store.move_design(old_path, new_path) {
        log::warn!("agent_chat store: move design on rename failed: {e}");
    }
}

/// Flush or discard a tab's conversation right before the tab closes.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_tab_closing(app: &mut SolveApp, idx: usize, discard_unsaved_now: bool) {
    let Some(store) = store_for(app) else { return };
    if app.preferences.agent_shared_session {
        let closing_tab = if idx == app.docs.active { app.docs.current_tab() } else { app.docs.slot_mut(idx).map_or(0, |s| s.tab) };
        let targets_closing = !app.agent_chat.following_document
            && (app.agent_chat.is_busy_on_tab(closing_tab)
                || (idx == app.docs.active && app.agent_chat.target_tab().is_none() && app.agent_chat.has_active_turn()));
        if targets_closing {
            if idx == app.docs.active {
                finish_turn(&mut app.agent_chat, &mut app.session);
            } else {
                let SolveApp { agent_chat, docs, .. } = app;
                if let Some(slot) = docs.slot_mut(idx) {
                    finish_turn(agent_chat, &mut slot.session);
                }
            }
        }
        let _ = persist_chat(&store, &store::StoreKey::Shared, &mut app.agent_chat);
        return;
    }
    if idx == app.docs.active {
        if let Some(key) = app.session.path.as_deref().and_then(store::StoreKey::design) {
            if app.agent_chat.target_tab().is_none_or(|t| t == app.docs.current_tab()) {
                finish_turn(&mut app.agent_chat, &mut app.session);
            }
            let _ = persist_chat(&store, &key, &mut app.agent_chat);
        } else if discard_unsaved_now {
            app.agent_chat.discarding_for_close = true;
            if let Some(id) = app.autosave.as_ref().and_then(|a| a.active.as_ref()).map(|s| s.id.clone()) {
                store.remove_unsaved(&id);
            }
            if let Some(id) = app.agent_chat.fallback_unsaved_id.take() {
                store.remove_unsaved(&id);
            }
        } else {
            // Suppress outgoing `switch` flush so the closing unsaved tab's directory is not
            // recreated right before `on_slot_discarded` removes it.
            app.agent_chat.discarding_for_close = true;
        }
        return;
    }
    if let Some(slot) = app.docs.slot_mut(idx) {
        if let Some(key) = slot.session.path.as_deref().and_then(store::StoreKey::design) {
            if slot.agent_chat.target_tab().is_none_or(|t| t == slot.tab) {
                finish_turn(&mut slot.agent_chat, &mut slot.session);
            }
            let _ = persist_chat(&store, &key, &mut slot.agent_chat);
        } else if discard_unsaved_now {
            slot.agent_chat.discarding_for_close = true;
            if let Some(id) = slot.autosave.as_ref().map(|s| s.id.clone()) {
                store.remove_unsaved(&id);
            }
            if let Some(id) = slot.agent_chat.fallback_unsaved_id.take() {
                store.remove_unsaved(&id);
            }
        } else {
            slot.agent_chat.discarding_for_close = true;
        }
    }
}

/// Remove an unsaved closed tab's storage folder after `switch` has already moved away from it, so
/// the outgoing tab-switch flush cannot recreate the discarded folder.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_slot_discarded(store_root: Option<&std::path::Path>, shared: bool, slot: &crate::documents::DocSlot) {
    if shared || slot.session.path.is_some() {
        return;
    }
    let Some(store) = store::Store::from_override(store_root) else { return };
    if let Some(id) = slot.autosave.as_ref().map(|s| s.id.as_str()) {
        store.remove_unsaved(id);
    }
    if let Some(id) = slot.agent_chat.fallback_unsaved_id.as_deref() {
        store.remove_unsaved(id);
    }
}

/// Open the archived chat history dialog for the active design.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn request_history(app: &mut SolveApp) {
    let entries =
        store_for(app).and_then(|store| store_key_for_active_mut(&store, app, false).map(|key| store.list_archives(&key))).unwrap_or_default();
    app.agent_chat.history_entries = entries;
    app.agent_chat.history_confirm_open = None;
    app.agent_chat.history_open = true;
}

/// Switch the active tab to an archived conversation, finishing any departing turn and archiving
/// the current non-empty chat (including its draft) first.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn restore_archive(app: &mut SolveApp, archive_id: &str) {
    let Some(store) = store_for(app) else { return };
    let Some(key) = store_key_for_active_mut(&store, app, false) else { return };
    // Finish any in-flight turn first so its `Item::Changes` and final text are captured before archiving.
    disconnect(app);
    let current = snapshot_chat(&app.agent_chat);
    let current_ref = (!current.is_empty()).then_some(&current);
    match store.restore_archive(&key, archive_id, current_ref) {
        Ok(Some(loaded)) => {
            apply_loaded_chat(&mut app.agent_chat, loaded);
            app.agent_chat.reset_scroll();
            app.agent_chat.history_open = false;
            app.agent_chat.history_confirm_open = None;
            app.agent_chat.history_entries = store.list_archives(&key);
        }
        Ok(None) => {
            app.agent_chat.history_entries = store.list_archives(&key);
        }
        Err(e) => {
            log::warn!("agent_chat store: restore archive {archive_id} failed: {e}");
            app.agent_chat.notice(solidcraft_ui_text::format("ui.agent_chat_restore_failed", &[("error", &e)]), true);
        }
    }
}

/// Delete one archived conversation from disk and refresh the open history dialog.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn delete_archive(app: &mut SolveApp, archive_id: &str) {
    let Some(store) = store_for(app) else { return };
    let Some(key) = store_key_for_active_mut(&store, app, false) else { return };
    if let Err(e) = store.delete_archive(&key, archive_id) {
        log::warn!("agent_chat store: delete archive {archive_id} failed: {e}");
    }
    app.agent_chat.history_entries = store.list_archives(&key);
}

/// Hidden note injected on the first turn after a restored session when the design changed
/// outside the conversation since the last saved turn.
#[cfg(not(target_arch = "wasm32"))]
const STALE_DESIGN_NOTE: &str = "[The design was modified outside this conversation since your last message. Inspect the current design before referencing entity, face, edge, or feature IDs.]";

/// Character budget for the fallback transcript-seeding context block.
#[cfg(not(target_arch = "wasm32"))]
const MAX_RESUME_SEED_CHARS: usize = 12_000;

/// Compute a lightweight, deterministic fingerprint of the current design's timeline, parameters,
/// and rollback marker so resumed sessions know whether the design changed while closed.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn design_fingerprint(doc: &solidcraft_engine::doc::Document) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(doc.name.as_bytes());
    hasher.update(b"\0");
    match doc.marker {
        Some(m) => {
            hasher.update(b"M");
            hasher.update((m as u64).to_le_bytes());
        }
        None => hasher.update(b"N"),
    }
    hasher.update((doc.params.len() as u64).to_le_bytes());
    for p in &doc.params {
        hasher.update(p.name.as_bytes());
        hasher.update(b"=");
        hasher.update(p.expr.as_bytes());
        hasher.update([u8::from(p.model), 0]);
    }
    hasher.update((doc.features.len() as u64).to_le_bytes());
    for f in &doc.features {
        hasher.update(f.id.to_le_bytes());
        hasher.update(f.name.as_bytes());
        hasher.update(b"\0");
        if let Ok(bytes) = serde_json::to_vec(f) {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(&bytes);
        }
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn normalize_base_url(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

/// Whether resuming a restored conversation on `entry` will send the saved transcript to a
/// different API agent or an edited endpoint URL than the one that saved it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn api_endpoint_differs(chat: &AgentChat, entry: &agents::Entry) -> bool {
    if !(chat.restored_from_store || chat.awaiting_first_resumed_turn) || chat.items.is_empty() || !entry.kind.is_api() {
        return false;
    }
    let owner_id = chat.saved_session_agent_id.as_deref().or(chat.agent_id.as_deref());
    let same_id = owner_id == Some(entry.id.as_str());
    let same_url = chat.saved_agent_base_url.as_deref().is_some_and(|saved| normalize_base_url(saved) == normalize_base_url(&entry.base_url));
    !(same_id && same_url)
}

/// Pre-send warning shown in the Assistant panel when a restored conversation would be shared with
/// a different API agent or an edited endpoint URL.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn api_resume_endpoint_notice(chat: &AgentChat, entry: Option<&agents::Entry>) -> Option<String> {
    let entry = entry?;
    api_endpoint_differs(chat, entry).then(|| tr!("ui.agent_chat_resume_endpoint_notice", service = &entry.name).to_string())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn api_resume_endpoint_notice(_chat: &AgentChat, _entry: Option<&agents::Entry>) -> Option<String> {
    None
}

/// Build structured `(user, text)` history turns for reloading an API backend from a saved
/// transcript, including concise tool/change summaries so the model retains CAD context.
/// `exclude_index` skips a newly submitted live `Item::User` that will be sent via `turn()`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn api_resume_history(items: &[Item], exclude_index: Option<usize>) -> Vec<backend::HistoryTurn> {
    let mut turns = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        if exclude_index == Some(idx) {
            continue;
        }
        match item {
            Item::User { text, files, .. } => {
                let mut body = text.trim().to_string();
                if !files.is_empty() {
                    if !body.is_empty() {
                        body.push('\n');
                    }
                    body.push_str("[Attached files: ");
                    body.push_str(&files.join(", "));
                    body.push(']');
                }
                if !body.is_empty() {
                    turns.push(backend::HistoryTurn { user: true, text: body });
                }
            }
            Item::Agent { thought: false, text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    turns.push(backend::HistoryTurn { user: false, text: trimmed.to_string() });
                }
            }
            Item::Changes { summary, .. } if !summary.is_empty() => {
                turns.push(backend::HistoryTurn { user: false, text: format!("[Design changes: {}]", summary.join("; ")) });
            }
            _ => {}
        }
    }
    turns
}

/// Build a bounded hidden handoff note from the saved plan and recent conversation turns when an
/// ACP agent cannot natively reload the previous session (or the user switched agents).
/// The entire returned block is strictly bounded to [`MAX_RESUME_SEED_CHARS`].
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn build_resume_context_note(items: &[Item], exclude_index: Option<usize>) -> Option<String> {
    let latest_plan = items.iter().rev().find_map(|item| match item {
        Item::Plan(entries) if !entries.is_empty() => Some(entries.as_slice()),
        _ => None,
    });
    let mut snippets: Vec<String> = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        if exclude_index == Some(idx) {
            continue;
        }
        match item {
            Item::User { text, .. } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    snippets.push(format!("User: {}", clip_chars(trimmed, 1_200)));
                }
            }
            Item::Agent { thought: false, text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    snippets.push(format!("Assistant: {}", clip_chars(trimmed, 1_600)));
                }
            }
            Item::Changes { summary, .. } if !summary.is_empty() => {
                snippets.push(format!("[Design changes: {}]", summary.join("; ")));
            }
            Item::Tool { title, status: Some(ToolStatus::Completed), .. } if !title.trim().is_empty() => {
                snippets.push(format!("[Tool completed: {}]", clip_chars(title.trim(), 160)));
            }
            _ => {}
        }
    }
    if latest_plan.is_none() && snippets.is_empty() {
        return None;
    }
    let mut out = String::from(
        "[Restored conversation context from an earlier SolidCraft session — the previous agent session could not be reloaded directly, so here is the saved plan and recent conversation. Inspect the current design before referencing face, edge, body, or feature IDs.]\n",
    );
    if let Some(plan) = latest_plan {
        let plan_heading = "\nSaved plan:\n";
        let plan_budget = MAX_RESUME_SEED_CHARS / 3;
        let mut plan_block = String::from(plan_heading);
        let mut plan_chars = plan_block.chars().count();
        for (step, status) in plan {
            let line = format!("- [{}] {}\n", clip_chars(status, 32), clip_chars(step, 200));
            let line_chars = line.chars().count();
            if plan_chars + line_chars > plan_budget {
                break;
            }
            plan_block.push_str(&line);
            plan_chars += line_chars;
        }
        if plan_block.len() > plan_heading.len() && out.chars().count() + plan_chars <= MAX_RESUME_SEED_CHARS {
            out.push_str(&plan_block);
        }
    }
    let conv_heading = "\nRecent conversation:\n";
    let heading_chars = conv_heading.chars().count();
    let mut used = out.chars().count();
    if !snippets.is_empty() && used + heading_chars < MAX_RESUME_SEED_CHARS {
        used += heading_chars;
        let mut kept = Vec::new();
        for line in snippets.into_iter().rev() {
            let sep = usize::from(!kept.is_empty());
            let line_chars = line.chars().count();
            if used + sep + line_chars <= MAX_RESUME_SEED_CHARS {
                used += sep + line_chars;
                kept.push(line);
            } else {
                if kept.is_empty() {
                    let avail = MAX_RESUME_SEED_CHARS.saturating_sub(used);
                    if avail > 0 {
                        kept.push(clip_chars(&line, avail));
                    }
                }
                break;
            }
        }
        kept.reverse();
        if !kept.is_empty() {
            out.push_str(conv_heading);
            out.push_str(&kept.join("\n"));
        }
    }
    Some(out)
}

#[cfg(not(target_arch = "wasm32"))]
fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let prefix: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{prefix}…")
    }
}

#[cfg(test)]
mod tests;
