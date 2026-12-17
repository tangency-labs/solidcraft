//! The host's side of a session, the same on every platform: the handshake, every feature (the
//! design, the view, the look and keys, saves, commands, tool calls, moves) and the placement of
//! the guest's surfaces. Only how messages travel (`S`, the transport) and how the guest's pixels
//! reach the screen differ, and those are the platform's host's: [`crate::host::Host`] on the
//! desktop (a child process, shared textures), [`crate::session::web::host::Host`] in the browser
//! (a page in an `iframe` or a window, a session for each page).
//!
//! It is driven from outside: [`HostSession::receive`] takes each message as it arrives, and
//! [`HostSession::beat`] runs liveness and deadlines; what the guest said comes out of
//! [`HostSession::take_events`], and the presentation's own notes (textures, frames, popups) go
//! back to the platform's host from `receive`.

use std::time::Duration;

use web_time::Instant;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::commands::{self, Catalogue, CommandSpec, Origin, Taken};
use crate::document::GuestWork;
use crate::envelope::{Class, Envelope, Expired, Failure, Progress};
use crate::mcp;
use crate::protocol::{
    AdapterId, AnyGuestNote, AnyGuestRequest, Bindings, COMMANDS, Camera, Clipboard, DESIGN, DOCUMENT, DesignChange, DesignOpen, Display, GuestNote,
    HelloFields, HostNote, HostRequest, KeyPressed, KeysTaken, LAYER3D, Look, POPUPS, Part, PartPlaced, PartRemoved, Resize, Role, SURFACES,
    SaveOutcome, Shown, Size, TOOL_SETS, ToolSet, ToolSets, VIEW, ViewSet, ViewState, WelcomeFields, fields_of, read_fields,
};
use crate::session::{self, AppInfo, Empty, Features, Hello, Inbound, Peer, Welcome};
use crate::transport::{MessageSender, Received};
use crate::undock;
use crate::{Error, Result};

/// What the host tells a guest in its answer to `session.hello`, and after.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// Who the host is.
    pub app: AppInfo,
    /// Panel size in physical pixels.
    pub width: u32,
    pub height: u32,
    pub pixels_per_point: f32,
    pub dark_mode: bool,
    /// Tool sets to show. Empty means the guest's own docked default.
    pub tool_sets: Vec<String>,
}

/// What the guest said, for the host app.
#[derive(Debug)]
pub enum HostEvent {
    /// The guest said hello and the host agreed the session.
    Connected {
        app: AppInfo,
        tool_sets: Vec<ToolSet>,
    },
    /// A new frame is ready (the desktop's frames, a part's popups).
    Frame,
    ToolSetsChanged(Vec<String>),
    /// Something failed that the session survives (a texture that could not be opened).
    Warning(String),
    /// The guest is gone: it closed, crashed, or broke the protocol. The panel should say so
    /// and offer a restart. The answers it left open came before this, each as its failure.
    Exited(String),
    /// The guest's answer to [`HostSession::save`] request `req`.
    Saved {
        req: u64,
        outcome: std::result::Result<SaveOutcome, Failure>,
    },
    /// The guest's answer to [`HostSession::set_design`] request `req`: `Ok` when it opened the design.
    Design {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to [`HostSession::run`] request `req`.
    Ran {
        req: u64,
        result: std::result::Result<Value, Failure>,
    },
    /// The user changed the view in the guest's viewport (feature `view`): the host takes it as its
    /// own. One that answered an older [`HostSession::set_view`] than the last is not reported.
    View(ViewState),
    /// The guest's answer to [`HostSession::set_look`] request `req` (feature `look`).
    LookTaken {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to [`HostSession::set_keys`] request `req` (feature `keys`): the actions it
    /// bound to the host's keys and those it has no command for.
    KeysTaken {
        req: u64,
        result: std::result::Result<KeysTaken, Failure>,
    },
    /// A key of this action, whose command the host owns, was pressed in the guest (feature `keys`):
    /// the host runs it as if the key had been pressed in its own window.
    KeyPressed(String),
    /// Whether the guest has work its file does not hold (feature `document`).
    Modified(bool),
    /// The user copied `text` in the guest: the host puts it on its clipboard (feature `clipboard`).
    Copied(String),
    /// How far the guest is with one of the host's requests.
    Progress(Progress),
    /// The guest's answer to [`HostSession::list_commands`] request `req`: its catalogue (feature
    /// `commands`).
    Catalogue {
        req: u64,
        result: std::result::Result<Catalogue, Failure>,
    },
    /// The guest's catalogue changed: list it again when it is needed.
    CommandsChanged {
        revision: u32,
    },
    /// The guest runs `name`, one of the commands of the host's catalogue
    /// ([`HostSession::set_catalogue`], which has checked it is there and enabled): run it and
    /// answer with [`HostSession::answer_run`].
    RunRequested {
        req: u64,
        name: String,
        params: Value,
        origin: Option<Origin>,
    },
    /// The guest no longer wants the answer to run `req`: stop it, and answer it once.
    RunCancelled(u64),
    /// The user asks, from inside the guest, for it to be `docked` in the host or to have a window
    /// of its own (feature `undock`): the host moves it, or does nothing.
    UndockWanted {
        docked: bool,
    },
    /// The user closed the guest's own window: the guest is kept, docked again and hidden, and the
    /// host stays in its own workspace. `docking`: the move back the session asked of a guest that
    /// stays (the desktop's process), whose [`HostEvent::Docked`] answer follows; `None` for a guest
    /// that went with its window (a page), whose state the session keeps
    /// ([`HostSession::take_kept`]) for the page the host shows it in next.
    UndockClosed {
        docking: Option<u64>,
    },
    /// The guest's answer to a move out of the host's surfaces, request `req`: `Ok` once its window
    /// shows. On a failure the guest stays docked.
    Undocked {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to a move back into the host's surfaces, request `req`.
    Docked {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to [`HostSession::mcp_tools`] request `req`: its MCP tools (feature `mcp`).
    McpTools {
        req: u64,
        result: std::result::Result<Vec<Value>, Failure>,
    },
    /// The guest's answer to [`HostSession::mcp_call`] request `req`: the tool's `CallToolResult`,
    /// or why it was not run or stopped (cancelled, the session ended).
    McpCalled {
        req: u64,
        result: std::result::Result<Value, Failure>,
    },
    /// The guest's tools changed: list them again (feature `mcp`).
    McpToolsChanged,
    /// The guest has drawn the host's surfaces once (`surface.drawn`): it may be shown.
    Drawn,
}

/// The host's own identity of a design (feature `design`), opaque here: the same identity is the
/// same design, whatever file holds it now (its own, or a copy of its unsaved changes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesignId(pub u64);

/// What a request the host sent was, so its answer reaches whatever asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Save,
    Design,
    Run,
    Look,
    Keys,
    Close,
    List,
    UndockOut,
    UndockIn,
    McpTools,
    McpCall,
}

/// A part placed on its own (feature `surfaces`): the size and room it was placed with.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    role: Role,
    serial: u32,
    size: (u32, u32, f32),
    room: Option<[f32; 4]>,
    at: Option<[f32; 2]>,
}

impl Placement {
    /// The `part.placed` that tells the guest how this part is placed; the room only with `popups`.
    fn note(&self, popups: bool) -> HostNote {
        let (width, height, scale) = self.size;
        let room = if popups { self.room } else { None };
        HostNote::PartPlaced(PartPlaced { role: self.role, serial: self.serial, size: Size { width, height }, scale, room, at: self.at })
    }
}

/// What the host does not send while the guest is in a window of its own: everything about the
/// surfaces it does not show (their size, visibility, placement, camera, input and frames).
fn about_surfaces(note: &HostNote) -> bool {
    matches!(
        note,
        HostNote::Resize(_)
            | HostNote::Shown(_)
            | HostNote::FrameNext(_)
            | HostNote::Pointer(_)
            | HostNote::Key(_)
            | HostNote::Text(_)
            | HostNote::Focus(_)
            | HostNote::Paste(_)
            | HostNote::PartPlaced(_)
            | HostNote::Camera(_)
    )
}

/// What every session of one guest shares, which a page the session moves to is given at once: the
/// host's look, keys and view, and the tool sets it shows.
#[derive(Clone, Debug, Default)]
pub struct Shared {
    look: Option<Look>,
    keys: Option<Bindings>,
    view: Option<ViewState>,
    tool_sets: Vec<String>,
}

/// How long a move between the panel and the guest's own window may take before it fails, on the
/// desktop: opening a window and drawing its first frame takes a fraction of it.
pub const MOVE_TIMEOUT: Duration = Duration::from_secs(10);

/// A note of the presentation the guest sent, with the handles beside it, for the platform's host.
pub type Presented<H> = (GuestNote, Vec<H>);

/// The host's side of one session.
pub struct HostSession<S: MessageSender> {
    peer: Peer<S, Asked>,
    config: HostConfig,
    /// What the host speaks here, and the presentation it requires of a guest.
    ours: Features,
    presentation: &'static [(&'static str, u32)],
    /// The GPU the guest draws on, for its welcome (the desktop's textures).
    adapter: Option<AdapterId>,
    events: Vec<HostEvent>,
    /// Why the session ended, once it has.
    exited: Option<String>,
    /// The session's id, from the first hello (a page the session moves to resumes it).
    id: Option<String>,
    /// The part of the panel the host's controls leave uncovered, last sent.
    clear: Option<[f32; 4]>,
    /// Where the panel lies in the guest's page (`surface.resize`'s `at`).
    panel_at: Option<[f32; 2]>,
    /// The guest changed the view and the host app has not taken its events since.
    view_untaken: bool,
    /// The serial of the last `surface.resize`.
    resize_serial: u32,
    /// Whether the host shows the panel, as last told to the guest.
    shown: bool,
    /// The parts placed on their own (feature `surfaces`).
    parts: Vec<Placement>,
    /// The serial of the last `part.placed`.
    part_serial: u32,
    /// The parts the guest offered in `session.hello`.
    offered: Vec<Part>,
    /// The design last named (feature `design`), and the last `design.change` request, which a
    /// newer one cancels.
    design: Option<DesignId>,
    design_change: Option<u64>,
    /// The guest's unsaved work (feature `document`).
    work: GuestWork,
    /// The camera last sent (feature `layer3d`), and its serial.
    camera: Option<Camera>,
    camera_serial: u32,
    /// The view last sent or taken (feature `view`), and the serial of the last `view.set` sent.
    view: Option<ViewState>,
    view_serial: u32,
    /// The look and keys last sent (features `look`, `keys`).
    sent: crate::handoff::Sent,
    /// The host's side of feature `commands`.
    commands: commands::Side,
    /// The guest is in a window of its own (feature `undock`), from `undock.out` until `undock.in`.
    undocked: bool,
    /// The last `undock.out` or `undock.in` sent: only its answer can change where the guest is.
    last_move: Option<u64>,
    /// How long a move may take; `None`: as long as it takes (the web's new page loads the app).
    move_timeout: Option<Duration>,
    /// The guest has drawn the host's surfaces once (`surface.drawn`).
    drawn: bool,
    /// What a guest page whose window was closed kept (`undock.closed`), until the host takes it.
    kept: Option<undock::Kept>,
}

impl<S: MessageSender> HostSession<S> {
    /// The host's side of a session over `peer` (waiting for the guest's hello): it speaks `ours`
    /// and requires `presentation` of a guest; `adapter` is named in the welcome; a move may take
    /// `move_timeout`.
    pub fn new(
        peer: Peer<S, Asked>,
        config: HostConfig,
        ours: &[(&str, u32)],
        presentation: &'static [(&'static str, u32)],
        adapter: Option<AdapterId>,
        move_timeout: Option<Duration>,
    ) -> Self {
        Self {
            peer,
            config,
            ours: ours.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect(),
            presentation,
            adapter,
            events: Vec::new(),
            exited: None,
            id: None,
            clear: None,
            panel_at: None,
            view_untaken: false,
            resize_serial: 0,
            shown: true,
            parts: Vec::new(),
            part_serial: 0,
            offered: Vec::new(),
            design: None,
            design_change: None,
            work: GuestWork::default(),
            camera: None,
            camera_serial: 0,
            view: None,
            view_serial: 0,
            sent: crate::handoff::Sent::default(),
            commands: commands::Side::default(),
            undocked: false,
            last_move: None,
            move_timeout,
            drawn: false,
            kept: None,
        }
    }

    /// A message from the guest, as it arrived. Returns a note of the presentation (textures,
    /// frames, popups) for the platform's host; everything else becomes events.
    pub fn receive<H: crate::transport::Blob>(&mut self, received: Received<Envelope, H>) -> Option<Presented<H>> {
        if self.exited.is_some() {
            return None;
        }
        let inbound = self.peer.receive::<AnyGuestRequest, AnyGuestNote, H>(received)?;
        self.take(inbound)
    }

    /// Liveness and deadlines at `now`: a quiet guest is pinged, a gone one ends the session, a
    /// request past its timeout fails (a move out that took too long is undone).
    pub fn beat(&mut self, now: Instant) {
        for Expired { req, kind, failure, .. } in self.peer.expire(now) {
            if matches!(kind, Asked::UndockOut)
                && self.last_move == Some(req)
                && let Err(e) = self.dock()
            {
                log::info!("the guest was not taken back after its move timed out: {e}");
            }
            self.events.extend(failed(req, kind, failure));
        }
        if self.exited.is_none()
            && let Some(inbound) = self.peer.beat::<AnyGuestRequest, AnyGuestNote, std::convert::Infallible>(now)
        {
            let _: Option<Presented<std::convert::Infallible>> = self.take(inbound);
        }
    }

    /// When [`HostSession::beat`] is due next.
    pub fn next_beat(&self) -> Option<Instant> {
        self.peer.next_beat()
    }

    /// What the guest said since the last call.
    pub fn take_events(&mut self) -> Vec<HostEvent> {
        // The host app has the guest's latest view now ([`HostSession::set_view`]).
        self.view_untaken = false;
        std::mem::take(&mut self.events)
    }

    fn take<H: crate::transport::Blob>(&mut self, inbound: Inbound<AnyGuestRequest, AnyGuestNote, Asked, H>) -> Option<Presented<H>> {
        match inbound {
            Inbound::Hello { req, hello } => self.hello(req, hello),
            Inbound::Request { req, request: AnyGuestRequest::Commands(request), .. } => self.guest_command(req, request),
            Inbound::Response { req, kind, cancelled, outcome } => {
                // A design the host replaced itself (a newer design.change) is nobody's news; a run
                // its caller cancelled is answered to the caller.
                if cancelled && kind == Asked::Design && outcome.as_ref().is_err_and(|failure| failure.class == Class::Cancelled) {
                    return None;
                }
                // A guest that could not open its window stays in the host's surfaces.
                if matches!(kind, Asked::UndockOut) && outcome.is_err() && self.last_move == Some(req) {
                    self.dock_state();
                }
                match answered(req, kind, outcome) {
                    Ok(event) => {
                        if let Some(HostEvent::Saved { req, outcome }) = &event {
                            self.work.answered(*req, outcome);
                        }
                        self.events.extend(event);
                    }
                    Err(e) => self.protocol_error(&e),
                }
            }
            Inbound::Note(AnyGuestNote::Base(note), handles) => return self.take_note(note, handles),
            Inbound::Note(AnyGuestNote::Undock(undock::GuestNote::Wanted(undock::Wanted { docked })), _) => {
                self.events.push(HostEvent::UndockWanted { docked });
            }
            Inbound::Note(AnyGuestNote::Undock(undock::GuestNote::Closed(closed)), handles) => self.undock_closed(closed, handles),
            Inbound::Note(AnyGuestNote::Commands(commands::Note::Changed(changed)), _) => {
                self.events.push(HostEvent::CommandsChanged { revision: changed.revision });
            }
            Inbound::Note(AnyGuestNote::Mcp(mcp::GuestNote::ToolsChanged(Empty {})), _) => self.events.push(HostEvent::McpToolsChanged),
            // The feature that holds the request says what a cancel of it stops; the host answers
            // the guest's other requests at once.
            Inbound::Cancel(req) if self.commands.runs(req) => self.events.push(HostEvent::RunCancelled(req)),
            Inbound::Cancel(req) => log::debug!("the guest cancelled request {req}, already answered"),
            Inbound::Progress(progress) => self.events.push(HostEvent::Progress(progress)),
            Inbound::Close { req } => {
                if let Err(e) = self.peer.answer(req, Err(Failure::unknown_method(session::CLOSE))) {
                    log::info!("the guest's session.close was not answered: {e}");
                }
            }
            Inbound::Ended { reason, unanswered } => {
                for (req, kind) in unanswered {
                    self.events.extend(failed(req, kind, session::ended(&reason)));
                }
                self.exited = Some(reason.clone());
                self.undocked = false;
                self.events.push(HostEvent::Exited(reason));
            }
        }
        None
    }

    /// Answer the guest's `session.hello`: agree the features, or refuse the guest.
    fn hello(&mut self, req: u64, hello: Hello) {
        let agreed = match session::accept(&hello, &self.ours, self.presentation) {
            Ok(agreed) => agreed,
            Err(failure) => {
                let ended = self.peer.refuse(req, failure);
                let _: Option<Presented<std::convert::Infallible>> = self.take(ended);
                return;
            }
        };
        let fields = match read_fields::<HelloFields>(&hello.fields) {
            Ok(fields) => fields,
            Err(e) => {
                let ended = self.peer.refuse(req, Failure::bad_params(session::HELLO, e));
                let _: Option<Presented<std::convert::Infallible>> = self.take(ended);
                return;
            }
        };
        let display = Display {
            size: Size { width: self.config.width, height: self.config.height },
            scale: self.config.pixels_per_point,
            dark: self.config.dark_mode,
            shown: self.shown,
            adapter: self.adapter.clone(),
        };
        let welcome = fields_of(&WelcomeFields { display })
            .map(|fields| Welcome { app: self.config.app.clone(), features: agreed.clone(), fields })
            .and_then(|welcome| self.peer.agree(req, agreed, &welcome));
        if let Err(e) = welcome {
            return self.end(&format!("the host's welcome was not sent: {e}"));
        }
        // The session's id is its first hello's; a page it moved to resumes it, and moves on with it.
        self.id = Some(hello.resume.clone().unwrap_or_else(|| format!("{}-{req}", hello.app.id)));
        self.offered = if self.speaks(SURFACES) { fields.parts.unwrap_or_default() } else { Vec::new() };
        let tool_sets = if self.speaks(TOOL_SETS) { fields.tool_sets.unwrap_or_default() } else { Vec::new() };
        // Each feature's state from before the guest said hello.
        self.send(HostNote::ToolSetsSet(ToolSets { enabled: self.config.tool_sets.clone() }));
        let offered = &self.offered;
        self.parts.retain(|placed| offered.iter().any(|part| part.role == placed.role));
        let popups = self.speaks(POPUPS);
        let early: Vec<HostNote> = self.parts.iter().map(|placed| placed.note(popups)).collect();
        for note in early {
            self.send(note);
        }
        if self.clear.is_some() || self.panel_at.is_some() {
            self.send_resize();
        }
        self.events.push(HostEvent::Connected { app: hello.app, tool_sets });
    }

    /// The guest lists the host's commands, or runs one.
    fn guest_command(&mut self, req: u64, request: commands::Request) {
        let answer = match self.commands.take(req, request) {
            Taken::Answer(answer) => answer,
            Taken::Run(run) => {
                return self.events.push(HostEvent::RunRequested { req, name: run.name, params: run.params, origin: run.origin });
            }
        };
        if let Err(e) = self.peer.answer(req, answer) {
            self.end(&format!("the guest stopped listening ({e})"));
        }
    }

    fn take_note<H>(&mut self, note: GuestNote, handles: Vec<H>) -> Option<Presented<H>> {
        match note {
            GuestNote::ToolSetsChanged(ToolSets { enabled }) => self.events.push(HostEvent::ToolSetsChanged(enabled)),
            // A change made after the host's last view is the host's now; one made before it is
            // overtaken by the host's.
            GuestNote::ViewChanged(ViewSet { serial, view }) => {
                if serial == self.view_serial {
                    self.view = Some(view);
                    self.view_untaken = true;
                    self.events.push(HostEvent::View(view));
                }
            }
            GuestNote::Modified(modified) => {
                self.work.noted(modified.modified);
                self.events.push(HostEvent::Modified(modified.modified));
            }
            GuestNote::Copied(Clipboard { text }) => self.events.push(HostEvent::Copied(text)),
            GuestNote::KeyPressed(KeyPressed { action }) => self.events.push(HostEvent::KeyPressed(action)),
            GuestNote::Drawn(Empty {}) => {
                self.drawn = true;
                self.events.push(HostEvent::Drawn);
            }
            presented @ (GuestNote::TextureAdded(_)
            | GuestNote::TextureRemoved(_)
            | GuestNote::FrameReady(_)
            | GuestNote::FrameRequest(_)
            | GuestNote::PopupsShown(_)) => return Some((presented, handles)),
        }
        None
    }

    /// The guest broke the protocol: the session says so and ends.
    pub fn protocol_error(&mut self, reason: &str) {
        let ended = self.peer.protocol_error(reason);
        let _: Option<Presented<std::convert::Infallible>> = self.take(ended);
    }

    /// End the session for `reason`, failing what it left unanswered.
    pub fn end(&mut self, reason: &str) {
        let ended = self.peer.end(reason);
        let _: Option<Presented<std::convert::Infallible>> = self.take(ended);
    }

    /// Send `note` when its feature was agreed, and while the guest is in the host's surfaces when
    /// it is about them; a failed send ends the session.
    pub fn send(&mut self, note: HostNote) {
        if self.undocked && about_surfaces(&note) {
            return;
        }
        if let Err(e) = self.peer.note(&note, Vec::new()) {
            self.end(&format!("the guest stopped listening ({e})"));
        }
    }

    /// [`HostSession::send`] with handles beside the note (the desktop's textures).
    pub fn send_with(&mut self, note: &HostNote, handles: Vec<S::Handle>) -> Result<bool> {
        self.peer.note(note, handles)
    }

    /// What this session gave the guest that every session of it shares ([`Shared`]).
    pub fn shared(&self) -> Shared {
        Shared { look: self.sent.look().cloned(), keys: self.sent.keys().cloned(), view: self.view, tool_sets: self.config.tool_sets.clone() }
    }

    /// Give the guest what another session of it was given ([`HostSession::shared`]): a page the
    /// session moves to shows the host's look, keys, view and tool sets from its first frame.
    pub fn give_shared(&mut self, shared: &Shared) {
        if let Some(look) = &shared.look {
            self.set_look(look);
        }
        if let Some(keys) = &shared.keys {
            self.set_keys(keys);
        }
        if let Some(view) = shared.view {
            self.set_view(view);
        }
        if shared.tool_sets != self.config.tool_sets {
            self.set_tool_sets(shared.tool_sets.clone());
        }
    }

    /// The guest's unsaved work, as it said and as the host's saves left it (feature `document`).
    pub fn work(&self) -> &GuestWork {
        &self.work
    }

    pub fn is_connected(&self) -> bool {
        self.peer.is_running()
    }

    /// Whether the guest is ready to be shown: its session runs and it has drawn the host's
    /// surfaces once (`surface.drawn`).
    pub fn is_ready(&self) -> bool {
        self.peer.is_running() && self.drawn
    }

    pub fn has_exited(&self) -> bool {
        self.exited.is_some()
    }

    /// The session's id, once the guest said hello: what a page the session moves to resumes.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Whether the session agreed `feature` at `version` or later.
    pub fn speaks(&self, feature: (&str, u32)) -> bool {
        self.peer.speaks(feature)
    }

    /// The parts of its interface the guest offered to be drawn on their own (feature `surfaces`).
    pub fn offered_parts(&self) -> &[Part] {
        &self.offered
    }

    /// Whether the guest offered part `role` (feature `surfaces`).
    pub fn offers(&self, role: Role) -> bool {
        self.offered.iter().any(|part| part.role == role)
    }

    /// Tell the guest its panel changed size (physical pixels). Cheap to call every frame: it only
    /// sends when something changed.
    pub fn resize(&mut self, width: u32, height: u32, pixels_per_point: f32) {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height, pixels_per_point) == (self.config.width, self.config.height, self.config.pixels_per_point) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.config.pixels_per_point = pixels_per_point;
        self.send_resize();
    }

    /// The host's theme for the guest's welcome (a session not yet started).
    pub fn set_dark(&mut self, dark: bool) {
        self.config.dark_mode = dark;
    }

    /// Tell the guest which part of its panel the host's own controls leave uncovered,
    /// `[x, y, width, height]` in the panel's points (`None`: all of it); see `surface.resize`.
    /// Cheap to call every frame: it only sends when something changed.
    pub fn set_clear(&mut self, clear: Option<[f32; 4]>) {
        if clear == self.clear {
            return;
        }
        self.clear = clear;
        self.send_resize();
    }

    /// Tell the guest where its panel lies in its page, `[x, y]` in points (`None`: at its
    /// corner); see `surface.resize`. Sends only when it changed.
    pub fn set_panel_at(&mut self, at: Option<[f32; 2]>) {
        if at == self.panel_at {
            return;
        }
        self.panel_at = at;
        self.send_resize();
    }

    /// Send `surface.resize` once connected; before, the answer to `session.hello` carries the size.
    fn send_resize(&mut self) {
        if !self.peer.is_running() {
            return;
        }
        self.resize_serial = self.resize_serial.wrapping_add(1);
        let HostConfig { width, height, pixels_per_point, .. } = self.config;
        let resize =
            Resize { serial: self.resize_serial, size: Size { width, height }, scale: pixels_per_point, clear: self.clear, at: self.panel_at };
        self.send(HostNote::Resize(resize));
    }

    /// The size last given to the guest, in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Whether the host shows the panel. Cheap to call every frame. Returns whether it changed.
    pub fn set_shown(&mut self, shown: bool) -> bool {
        if self.shown == shown {
            return false;
        }
        self.shown = shown;
        self.send(HostNote::Shown(Shown { shown }));
        true
    }

    /// Whether the host shows the panel, as last told to the guest.
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// Show part `role` on its own, at this size (physical pixels) and scale, with the room its
    /// popups may use (feature `popups`): `[x, y, width, height]` in the part's points from its
    /// top-left corner. Cheap to call every frame: it only sends when something changed. Ignored
    /// for a part the guest did not offer, once it has said hello.
    /// `at`: where the part lies in the guest's page (`part.placed`'s `at`), for a presentation
    /// whose one page holds every surface.
    pub fn place_part(&mut self, role: Role, width: u32, height: u32, pixels_per_point: f32, room: Option<[f32; 4]>, at: Option<[f32; 2]>) {
        if self.peer.is_running() && !self.offers(role) {
            return;
        }
        let size = (width.max(1), height.max(1), pixels_per_point);
        let serial = self.part_serial.wrapping_add(1);
        match self.parts.iter_mut().find(|placed| placed.role == role) {
            Some(placed) if (placed.size, placed.room, placed.at) == (size, room, at) => return,
            Some(placed) => {
                placed.size = size;
                placed.room = room;
                placed.at = at;
                placed.serial = serial;
            }
            None => self.parts.push(Placement { role, serial, size, room, at }),
        }
        self.part_serial = serial;
        let popups = self.speaks(POPUPS);
        if let Some(note) = self.parts.iter().find(|placed| placed.role == role).map(|placed| placed.note(popups)) {
            self.send(note);
        }
    }

    /// Whether part `role` is placed on its own.
    pub fn is_placed(&self, role: Role) -> bool {
        self.parts.iter().any(|placed| placed.role == role)
    }

    /// Stop showing part `role` on its own: the guest draws it inside the panel again. Returns
    /// whether it was placed.
    pub fn remove_part(&mut self, role: Role) -> bool {
        let Some(index) = self.parts.iter().position(|placed| placed.role == role) else { return false };
        self.parts.remove(index);
        self.send(HostNote::PartRemoved(PartRemoved { role }));
        true
    }

    pub fn set_tool_sets(&mut self, enabled: Vec<String>) {
        self.config.tool_sets = enabled.clone();
        self.send(HostNote::ToolSetsSet(ToolSets { enabled }));
    }

    /// The tool sets the host shows (empty: the guest's own docked default).
    pub fn tool_sets(&self) -> &[String] {
        &self.config.tool_sets
    }

    /// Ask the guest to save its work, as the user just saved in the host. Returns the request's
    /// id, which its [`HostEvent::Saved`] answer carries. No timeout: a save that needs a file
    /// chosen waits for the user. Refused when the session did not agree [`DOCUMENT`].
    pub fn save(&mut self) -> Result<u64> {
        if self.is_connected() && !self.speaks(DOCUMENT) {
            return Err(Error("this version of the guest cannot save from the host".into()));
        }
        let req = self.peer.request(Asked::Save, &HostRequest::Save(Empty {}), None)?;
        self.work.asked(req);
        Ok(req)
    }

    /// Run the guest's command `run.name`, as its own control channel would. Returns the request's
    /// id, which its [`HostEvent::Ran`] answer carries; past `timeout` it fails with `Timeout` and
    /// the guest is told to stop. Refused when the session did not agree [`COMMANDS`].
    pub fn run(&mut self, run: commands::Run, timeout: Option<Duration>) -> Result<u64> {
        if self.is_connected() && !self.speaks(COMMANDS) {
            return Err(Error("this version of the guest cannot run commands from the host".into()));
        }
        self.peer.request(Asked::Run, &commands::Request::Run(run), timeout)
    }

    /// Ask for the guest's catalogue (feature `commands`): its answer is [`HostEvent::Catalogue`]
    /// for the returned request.
    pub fn list_commands(&mut self, timeout: Option<Duration>) -> Result<u64> {
        if self.is_connected() && !self.speaks(COMMANDS) {
            return Err(Error("this version of the guest has no catalogue".into()));
        }
        self.peer.request(Asked::List, &commands::Request::List(Empty {}), timeout)
    }

    /// Ask the guest for its MCP tools (feature `mcp`): its answer is [`HostEvent::McpTools`] for
    /// the returned request.
    pub fn mcp_tools(&mut self) -> Result<u64> {
        self.peer.request(Asked::McpTools, &mcp::HostRequest::Tools(Empty {}), None)
    }

    /// Call the guest's tool `name` with `arguments`, its files kept to `roots`, waiting at most
    /// `timeout` (feature `mcp`): its answer is [`HostEvent::McpCalled`] for the returned request,
    /// its progress [`HostEvent::Progress`]; [`HostSession::cancel_within`] asks the guest to stop it.
    pub fn mcp_call(&mut self, name: &str, arguments: Value, roots: Option<Vec<String>>, timeout: Duration) -> Result<u64> {
        let call = mcp::Call { name: name.to_owned(), arguments, roots };
        self.peer.request(Asked::McpCall, &mcp::HostRequest::Call(call), Some(timeout))
    }

    /// Stop the guest's work on request `req` (`core.cancel`): it still answers, with its result or
    /// as cancelled, within `grace`; past it the request is answered as cancelled, and the guest's
    /// late answer goes to nobody.
    pub fn cancel_within(&mut self, req: u64, grace: Duration) -> Result<bool> {
        self.peer.cancel_within(req, grace)
    }

    /// The commands the host lets the guest run, as they are now: the guest is told when they
    /// change (`commands.changed`). Cheap to call every frame.
    pub fn set_catalogue(&mut self, commands: Vec<CommandSpec>) {
        if let Some(changed) = self.commands.publish(commands)
            && let Err(e) = self.peer.note(&changed, Vec::new())
        {
            log::info!("{} was not sent: {e}", session::Message::name(&changed));
        }
    }

    /// Answer the guest's run `req` ([`HostEvent::RunRequested`]) with the command's reply or its
    /// failure. Returns whether it was still open (a cancelled run answered already is not).
    pub fn answer_run(&mut self, req: u64, result: std::result::Result<Value, Failure>) -> Result<bool> {
        self.commands.answered(req);
        self.peer.answer(req, result)
    }

    /// Give design `design`, named `name`, as the guest's geometry (feature `design`): its file's
    /// `bytes` beside the request, and `path`, where the host keeps that file on this computer, when
    /// it does. `design.open` the first time or for another design, `design.change` after, for the
    /// same design changed; a newer `design.change` cancels the one the guest is still taking.
    /// `bodies`: the bodies the user works on (empty: all). Returns the request's id, which its
    /// [`HostEvent::Design`] answer carries. Refused when the session did not agree [`DESIGN`].
    pub fn set_design(&mut self, design: DesignId, name: &str, bytes: &[u8], path: Option<String>, bodies: Vec<String>) -> Result<u64>
    where
        S::Handle: crate::transport::Blob,
    {
        if self.is_connected() && !self.speaks(DESIGN) {
            return Err(Error("this version of the guest cannot take the host's design".into()));
        }
        let file = <S::Handle as crate::transport::Blob>::of(bytes)?;
        let request = design_request(self.design, design, name, bytes.len() as u64, path, bodies);
        let change = matches!(request, HostRequest::DesignChange(_));
        let req = self.peer.request_with(Asked::Design, &request, None, vec![file])?;
        let older = std::mem::replace(&mut self.design_change, change.then_some(req));
        if let Some(older) = older.filter(|_| change) {
            self.peer.cancel(older)?;
        }
        self.design = Some(design);
        Ok(req)
    }

    /// The design last named to the guest (feature `design`).
    pub fn design(&self) -> Option<DesignId> {
        self.design
    }

    /// The host's design is gone (feature `design`); the guest keeps its model.
    pub fn clear_design(&mut self) {
        self.design_change = None;
        if self.design.take().is_some() {
            self.send(HostNote::DesignClose(Empty {}));
        }
    }

    /// The host's camera, for the `Layer3d` part (feature `layer3d`). Cheap to call every frame: it
    /// only sends when the camera moved, and only when the session agreed [`LAYER3D`]. Returns the
    /// serial the new camera was sent with, when it was sent: its layer frame names it.
    pub fn set_camera(&mut self, camera: Camera) -> Option<u32> {
        let unchanged = self.camera.is_some_and(|last| Camera { serial: last.serial, ..camera } == last);
        if unchanged || !self.speaks(LAYER3D) {
            return None;
        }
        self.camera_serial = self.camera_serial.wrapping_add(1);
        let camera = Camera { serial: self.camera_serial, ..camera };
        self.camera = Some(camera);
        self.send(HostNote::Camera(camera));
        Some(self.camera_serial)
    }

    /// Give the guest the host's look (feature `look`) when it differs from the last one sent.
    /// Returns the request's id; `None` when nothing was sent (the same look, or a session that did
    /// not agree [`crate::protocol::LOOK`] or has not started). Cheap to call every frame.
    pub fn set_look(&mut self, look: &Look) -> Option<u64> {
        self.sent.give_look(&mut self.peer, Asked::Look, look)
    }

    /// Give the guest the host's keys for the actions both apps have (feature `keys`) when they
    /// differ from the last ones sent. Returns the request's id; `None` when nothing was sent.
    pub fn set_keys(&mut self, bindings: &Bindings) -> Option<u64> {
        self.sent.give_keys(&mut self.peer, Asked::Keys, bindings)
    }

    /// Give the guest the host's view (feature `view`), when it differs from the last one sent or
    /// taken from the guest. Returns the `view.set`'s serial; `None` when nothing was sent (the same
    /// view, or a session that did not agree [`VIEW`]).
    pub fn set_view(&mut self, view: ViewState) -> Option<u32> {
        // Until the host app takes the guest's latest view ([`HostSession::take_events`]), its own
        // is older than the guest's: sent, it would put the guest's view back where it was.
        if self.view == Some(view) || self.view_untaken || !self.speaks(VIEW) {
            return None;
        }
        self.view_serial = self.view_serial.wrapping_add(1);
        self.view = Some(view);
        self.send(HostNote::ViewSet(ViewSet { serial: self.view_serial, view }));
        Some(self.view_serial)
    }

    /// The serial of the last `view.set` sent: how many times the host gave the guest its view.
    pub fn view_serial(&self) -> u32 {
        self.view_serial
    }

    /// Move the guest into a top-level window of its own (feature `undock`), at `rect` in screen
    /// points (`[x, y, width, height]`, where its panel was) or where the window system puts it.
    /// From now until [`HostSession::dock`] the host shows none of the guest's surfaces and sends
    /// nothing for them. Returns the request's id, which its [`HostEvent::Undocked`] answer carries.
    pub fn undock(&mut self, rect: Option<[f32; 4]>) -> Result<u64> {
        let req = self.peer.request(Asked::UndockOut, &undock::HostRequest::Out(undock::Out { rect }), self.move_timeout)?;
        self.undocked = true;
        self.last_move = Some(req);
        Ok(req)
    }

    /// Take the guest back into the host's surfaces (feature `undock`), which the caller shows
    /// again. Returns the request's id, which its [`HostEvent::Docked`] answer carries.
    pub fn dock(&mut self) -> Result<u64> {
        let req = self.peer.request(Asked::UndockIn, &undock::HostRequest::In(Empty {}), self.move_timeout)?;
        self.last_move = Some(req);
        self.dock_state();
        Ok(req)
    }

    /// The guest is in the host's surfaces again: tell it how they are now, which it was not told
    /// while it was out.
    fn dock_state(&mut self) {
        self.undocked = false;
        self.send_resize();
        self.send(HostNote::Shown(Shown { shown: self.shown }));
        let popups = self.speaks(POPUPS);
        let placed: Vec<HostNote> = self.parts.iter().map(|placed| placed.note(popups)).collect();
        for note in placed {
            self.send(note);
        }
        if let Some(camera) = self.camera {
            self.send(HostNote::Camera(camera));
        }
    }

    /// The user closed the guest's own window (`undock.closed`): the guest is kept. One that stays
    /// is docked back at once, hidden; a page that goes with its window left its state, kept for
    /// the page the host shows it in next ([`HostSession::take_kept`]).
    fn undock_closed<H: crate::transport::Blob>(&mut self, closed: undock::Closed, handles: Vec<H>) {
        let docking = match closed.kept {
            Some(kept) => {
                let blobs = if handles.len() == kept.blobs.len() {
                    handles.into_iter().zip(&kept.blobs).map(|(handle, len)| handle.read(*len)).collect::<std::io::Result<Vec<_>>>()
                } else {
                    Err(std::io::Error::other(format!("{} blobs named, {} beside the note", kept.blobs.len(), handles.len())))
                };
                match blobs {
                    Ok(blobs) => self.kept = Some(undock::Kept { state: kept.state, blobs }),
                    Err(e) => self.events.push(HostEvent::Warning(format!("the state of the guest's closed window did not arrive: {e}"))),
                }
                None
            }
            None => match self.dock() {
                Ok(req) => Some(req),
                Err(e) => {
                    self.events.push(HostEvent::Warning(format!("the guest whose window was closed was not docked back: {e}")));
                    None
                }
            },
        };
        self.events.push(HostEvent::UndockClosed { docking });
    }

    /// What a guest page whose window was closed kept, once (`undock.closed`).
    pub fn take_kept(&mut self) -> Option<undock::Kept> {
        self.kept.take()
    }

    /// Whether the guest is in a window of its own: from [`HostSession::undock`] until
    /// [`HostSession::dock`], or until the guest refused to move.
    pub fn is_undocked(&self) -> bool {
        self.undocked
    }

    /// Ask the guest to close (`session.close`). It answers and exits, which ends the session.
    pub fn close(&mut self) -> Result<u64> {
        self.peer.session_request(Asked::Close, session::CLOSE, Some(session::CLOSE_GRACE))
    }

    /// Ask the guest to stop moving, request `req` (the web's move given up).
    pub fn cancel(&mut self, req: u64) -> Result<bool> {
        self.peer.cancel(req)
    }
}

/// What giving `design` (a file of `size` bytes, kept at `path`) asks of the guest after `last`: a
/// change for the same design, wherever it is kept now; an open for another.
fn design_request(last: Option<DesignId>, design: DesignId, name: &str, size: u64, path: Option<String>, bodies: Vec<String>) -> HostRequest {
    if last == Some(design) {
        HostRequest::DesignChange(DesignChange { bodies, size, path })
    } else {
        HostRequest::DesignOpen(DesignOpen { name: name.to_owned(), bodies, size, path })
    }
}

/// The event of request `req`'s answer, read as the result of its `kind`; `None` for a request
/// nobody waits on. A result that does not read is the guest breaking the protocol.
fn answered(req: u64, kind: Asked, outcome: std::result::Result<Value, Failure>) -> std::result::Result<Option<HostEvent>, String> {
    fn read<T: DeserializeOwned>(
        kind: Asked,
        outcome: std::result::Result<Value, Failure>,
    ) -> std::result::Result<std::result::Result<T, Failure>, String> {
        match outcome {
            Ok(result) => serde_json::from_value(result).map(Ok).map_err(|e| format!("its answer to {kind:?} does not read: {e}")),
            Err(failure) => Ok(Err(failure)),
        }
    }
    Ok(match kind {
        Asked::Save => Some(HostEvent::Saved { req, outcome: read::<SaveOutcome>(kind, outcome)? }),
        Asked::Design => Some(HostEvent::Design { req, result: read::<Empty>(kind, outcome)?.map(|_| ()) }),
        Asked::Run => Some(HostEvent::Ran { req, result: outcome }),
        Asked::Look => Some(HostEvent::LookTaken { req, result: read::<Empty>(kind, outcome)?.map(|_| ()) }),
        Asked::Keys => Some(HostEvent::KeysTaken { req, result: read::<KeysTaken>(kind, outcome)? }),
        Asked::List => Some(HostEvent::Catalogue { req, result: read::<Catalogue>(kind, outcome)? }),
        Asked::McpTools => Some(HostEvent::McpTools { req, result: read::<mcp::ToolList>(kind, outcome)?.map(|list| list.tools) }),
        Asked::McpCall => Some(HostEvent::McpCalled { req, result: outcome }),
        Asked::Close => {
            // The guest exits after its answer; a refusal is only for the log.
            if let Err(failure) = read::<Empty>(kind, outcome)? {
                log::info!("the guest's answer to session.close: {failure}");
            }
            None
        }
        Asked::UndockOut => Some(HostEvent::Undocked { req, result: read::<Empty>(kind, outcome)?.map(|_| ()) }),
        Asked::UndockIn => Some(HostEvent::Docked { req, result: read::<Empty>(kind, outcome)?.map(|_| ()) }),
    })
}

/// The event of request `req` failing with `failure`, unanswered.
fn failed(req: u64, kind: Asked, failure: Failure) -> Option<HostEvent> {
    // A failure reads as any result.
    answered(req, kind, Err(failure)).ok().flatten()
}

#[cfg(test)]
mod design_tests {
    use super::*;

    /// A saved design edited (now unsaved, kept nowhere) and saved again stays one design: each is
    /// a change, with or without its file's place; another design is an open.
    #[test]
    fn the_same_design_kept_elsewhere_is_a_change() {
        let saved = Some("/work/part.solidcraft".to_owned());
        let part = DesignId(7);
        assert!(
            matches!(design_request(None, part, "part", 10, saved.clone(), Vec::new()), HostRequest::DesignOpen(DesignOpen { path, .. }) if path == saved)
        );
        let edited = design_request(Some(part), part, "part", 11, None, Vec::new());
        assert!(matches!(edited, HostRequest::DesignChange(DesignChange { path: None, size: 11, .. })), "an edit is unsaved");
        let resaved = design_request(Some(part), part, "part", 12, saved.clone(), Vec::new());
        assert!(matches!(resaved, HostRequest::DesignChange(DesignChange { ref path, .. }) if *path == saved), "a save keeps it again");
        let other = design_request(Some(part), DesignId(8), "other", 10, saved, Vec::new());
        assert!(matches!(other, HostRequest::DesignOpen(DesignOpen { name, .. }) if name == "other"), "another design in the same file");
    }
}
