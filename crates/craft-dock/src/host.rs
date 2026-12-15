//! The host role: an app that shows another app in one of its panels.
//!
//! The host starts the guest as a child process, answers its `session.hello`, opens the textures
//! the guest adds on its own wgpu device, and keeps track of which one holds each surface's latest
//! finished frame. The session ([`Peer`]) numbers, answers, cancels and gates the messages.

use std::collections::{HashMap, HashSet};
use std::process::{Child, Command};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::commands::{self, Catalogue, CommandSpec, Origin, Taken};
use crate::document::GuestWork;
use crate::envelope::{Class, Envelope, Failure, Progress};
use crate::mcp;
use crate::protocol::{
    ALL, AdapterId, AnyGuestNote, AnyGuestRequest, Bindings, COMMANDS, Camera, Clipboard, DESIGN, DESKTOP_PRESENTATION, DOCUMENT, DesignChange,
    DesignOpen, Display, FrameNext, FrameReady, GuestNote, HelloFields, HostNote, HostRequest, KeyPressed, KeysTaken, LAYER3D, Look, POPUPS, Part,
    PartPlaced, PartRemoved, Resize, Role, SURFACES, SaveOutcome, Shown, Size, Surface, TOOL_SETS, TextureAdded, TextureId, ToolSet, ToolSets, VIEW,
    ViewSet, ViewState, WelcomeFields, fields_of, read_fields,
};
use crate::session::{self, AppInfo, Empty, Features, Hello, Inbound, Peer, Welcome};
use crate::surface::{self, ImportSource, SharedTexture};
use crate::transport::desktop::{self, Fd, Sender};
use crate::transport::{MessageReceiver, Received};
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

#[derive(Debug)]
pub enum HostEvent {
    /// The guest said hello and the host agreed the session.
    Connected {
        app: AppInfo,
        tool_sets: Vec<ToolSet>,
    },
    /// A new frame is ready; see [`Host::frame`].
    Frame,
    ToolSetsChanged(Vec<String>),
    /// Something failed that the session survives (a texture that could not be opened).
    Warning(String),
    /// The guest is gone: it closed, crashed, or broke the protocol. The panel should say so
    /// and offer a restart. The answers it left open came before this, each as its failure.
    Exited(String),
    /// The guest's answer to [`Host::save`] request `req`.
    Saved {
        req: u64,
        outcome: std::result::Result<SaveOutcome, Failure>,
    },
    /// The guest's answer to [`Host::set_design`] request `req`: `Ok` when it opened the design.
    Design {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to [`Host::run`] request `req`.
    Ran {
        req: u64,
        result: std::result::Result<Value, Failure>,
    },
    /// The user changed the view in the guest's viewport (feature `view`): the host takes it as its
    /// own. One that answered an older [`Host::set_view`] than the last is not reported.
    View(ViewState),
    /// The guest's answer to [`Host::set_look`] request `req` (feature `look`).
    LookTaken {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to [`Host::set_keys`] request `req` (feature `keys`): the actions it bound
    /// to the host's keys and those it has no command for.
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
    /// The guest's answer to [`Host::list_commands`] request `req`: its catalogue (feature
    /// `commands`).
    Catalogue {
        req: u64,
        result: std::result::Result<Catalogue, Failure>,
    },
    /// The guest's catalogue changed: list it again when it is needed.
    CommandsChanged {
        revision: u32,
    },
    /// The guest runs `name`, one of the commands of the host's catalogue ([`Host::set_catalogue`],
    /// which has checked it is there and enabled): run it and answer with [`Host::answer_run`].
    RunRequested {
        req: u64,
        name: String,
        params: Value,
        origin: Option<Origin>,
    },
    /// The guest no longer wants the answer to run `req`: stop it, and answer it once.
    RunCancelled(u64),
    /// The user asks, from inside the guest, for it to be `docked` in the host or to have a window
    /// of its own (feature `undock`): the host answers with [`Host::dock`] or [`Host::undock`], or
    /// does nothing.
    UndockWanted {
        docked: bool,
    },
    /// The user closed the guest's own window: it goes back into the host, which calls
    /// [`Host::dock`].
    UndockClosed,
    /// The guest's answer to [`Host::undock`] request `req`: `Ok` once its window shows. On a
    /// failure the guest stays docked.
    Undocked {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to [`Host::dock`] request `req`: `Ok` once its first frame for the host's
    /// surfaces is ready.
    Docked {
        req: u64,
        result: std::result::Result<(), Failure>,
    },
    /// The guest's answer to [`Host::mcp_tools`] request `req`: its MCP tools (feature `mcp`).
    McpTools {
        req: u64,
        result: std::result::Result<Vec<Value>, Failure>,
    },
    /// The guest's answer to [`Host::mcp_call`] request `req`: the tool's `CallToolResult`, or why
    /// it was not run or stopped (cancelled, the session ended).
    McpCalled {
        req: u64,
        result: std::result::Result<Value, Failure>,
    },
    /// The guest's tools changed: list them again (feature `mcp`).
    McpToolsChanged,
}

/// The frame currently on show.
pub struct Frame {
    /// The texture's own key, never used for another: use it to key a texture registration.
    pub key: u64,
    pub view: wgpu::TextureView,
    /// The part of the texture the frame fills, from its top-left, in physical pixels.
    pub width: u32,
    pub height: u32,
    /// The whole texture, which is usually larger than the frame.
    pub texture_width: u32,
    pub texture_height: u32,
    /// The serial of the camera a `Layer3d` frame was drawn from; 0 for other surfaces.
    pub camera: u32,
    /// The guest's id for the texture.
    texture: u32,
}

/// A texture the guest added, opened on the host's device.
struct Imported {
    /// Never reused, unlike the guest's id, which may name a new texture once the old is removed.
    key: u64,
    texture: SharedTexture,
    size: Size,
    /// The host owns it from the frame that names it until it sends `texture.released`.
    held: bool,
}

/// A part placed on its own (feature `surfaces`): the size and room it was placed with, its frames,
/// and its popups' frames and where they are (feature `popups`).
struct Placed {
    role: Role,
    serial: u32,
    size: (u32, u32, f32),
    room: Option<[f32; 4]>,
    view: View,
    popups: View,
    popups_at: Option<[f32; 4]>,
}

impl Placed {
    /// The `part.placed` that tells the guest how this part is placed; the room only with `popups`.
    fn note(&self, popups: bool) -> HostNote {
        let (width, height, scale) = self.size;
        let room = if popups { self.room } else { None };
        HostNote::PartPlaced(PartPlaced { role: self.role, serial: self.serial, size: Size { width, height }, scale, room })
    }
}

/// One of the guest's surfaces as the host holds it: the frame on show.
#[derive(Default)]
struct View {
    frame: Option<Frame>,
}

/// What a request the host sent was, so its answer reaches whatever asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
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

/// How long a move between the panel and the guest's own window may take before it fails: opening
/// a window and drawing its first frame takes a fraction of it.
const MOVE_TIMEOUT: Duration = Duration::from_secs(10);

pub use crate::session::CLOSE_GRACE;

pub struct Host {
    /// The guest process; taken by the reaper when the host goes.
    child: Option<Child>,
    peer: Peer<Sender, Asked>,
    rx: mpsc::Receiver<Received<Envelope, Fd>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Textures no longer on show, by the guest's id and their key, sent here by the queue once
    /// every GPU command submitted when they were replaced has finished: only then can the guest
    /// draw into them.
    released_tx: mpsc::Sender<(u32, u64)>,
    released_rx: mpsc::Receiver<(u32, u64)>,
    adapter: AdapterId,
    config: HostConfig,
    /// The guest's textures, by its id.
    textures: HashMap<u32, Imported>,
    /// The ids of textures that could not be opened: their frames are skipped.
    unopened: HashSet<u32>,
    last_key: u64,
    /// The part of the panel the host's controls leave uncovered, last sent ([`Host::set_clear`]).
    clear: Option<[f32; 4]>,
    /// The serial of the last `surface.resize`.
    resize_serial: u32,
    panel: View,
    /// The parts placed on their own (feature `surfaces`), with the size they were placed at.
    parts: Vec<Placed>,
    /// The serial of the last `part.placed`.
    part_serial: u32,
    /// The parts the guest offered in `session.hello`.
    offered: Vec<Part>,
    frame_rate: crate::stats::FrameRate,
    /// The guest asked for a `frame.next` that has not been sent yet.
    frame_requested: bool,
    started: Instant,
    /// Why the session ended, once it has.
    exited: Option<String>,
    /// The design last named to the guest (feature `design`), and the last `design.change`
    /// request, which a newer one cancels.
    design: Option<DesignId>,
    /// The guest's unsaved work (feature `document`).
    work: GuestWork,
    design_change: Option<u64>,
    /// The camera last sent (feature `layer3d`), and its serial.
    camera: Option<Camera>,
    camera_serial: u32,
    /// The view last sent or taken (feature `view`), and the serial of the last `view.set` sent.
    view: Option<ViewState>,
    view_serial: u32,
    /// The look and keys last sent (features `look`, `keys`).
    sent: crate::handoff::Sent,
    /// Whether the host shows the panel, as last told to the guest.
    shown: bool,
    /// Whether the panel's frame on show was drawn since the panel was last shown: until then it is
    /// what the guest drew before it was hidden (another design, another view).
    panel_fresh: bool,
    /// The surfaces that have the keyboard; the guest has it while any does.
    focused: HashSet<Surface>,
    /// The keys the host keeps for itself while the guest has the keyboard ([`Host::keep_keys`]).
    kept: Vec<egui::KeyboardShortcut>,
    /// Whether the guest was last told it has the keyboard.
    focus_sent: bool,
    /// The modifiers held, as the host's input last said.
    modifiers: egui::Modifiers,
    /// The host's side of feature `commands`: the commands it lets the guest run, and the guest's
    /// runs of them still open.
    commands: commands::Side,
    /// The guest is in a window of its own (feature `undock`), from `undock.out` until `undock.in`.
    undocked: bool,
    /// The last `undock.out` or `undock.in` sent: only its answer can change where the guest is.
    last_move: Option<u64>,
}

impl Host {
    /// Start `command` as a guest. Returns at once; the handshake completes in [`Host::poll`].
    ///
    /// `wake` is called from another thread whenever the guest sent something, so the caller's
    /// event loop can wake up and call `poll` (for egui: `ctx.request_repaint()`).
    pub fn spawn(
        command: Command,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        adapter: &wgpu::Adapter,
        config: HostConfig,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Host> {
        let (child, tx, receiver) = desktop::spawn(command)?;
        let (released_tx, released_rx) = mpsc::channel();
        let (forward, rx) = mpsc::channel();
        receiver
            .listen(move |received: Received<Envelope, Fd>| {
                if let Received::Closed(reason) | Received::Malformed(reason) = &received {
                    log::info!("guest channel closed: {reason}");
                }
                if forward.send(received).is_ok() {
                    wake();
                }
            })
            .map_err(|e| Error(format!("could not start the reader thread: {e}")))?;
        Ok(Host {
            child: Some(child),
            peer: Peer::awaiting_hello(tx),
            rx,
            device: device.clone(),
            queue: queue.clone(),
            released_tx,
            released_rx,
            adapter: AdapterId::of(adapter),
            config,
            textures: HashMap::new(),
            unopened: HashSet::new(),
            last_key: 0,
            clear: None,
            resize_serial: 0,
            panel: View::default(),
            parts: Vec::new(),
            part_serial: 0,
            offered: Vec::new(),
            frame_rate: crate::stats::FrameRate::new("host: guest frames received"),
            frame_requested: false,
            started: Instant::now(),
            exited: None,
            design: None,
            work: GuestWork::default(),
            design_change: None,
            camera: None,
            camera_serial: 0,
            view: None,
            view_serial: 0,
            sent: crate::handoff::Sent::default(),
            shown: true,
            panel_fresh: false,
            focused: HashSet::new(),
            kept: Vec::new(),
            focus_sent: false,
            modifiers: egui::Modifiers::NONE,
            commands: commands::Side::default(),
            undocked: false,
            last_move: None,
        })
    }

    /// Handle everything the guest sent since the last call. Never blocks.
    pub fn poll(&mut self) -> Vec<HostEvent> {
        let mut events = Vec::new();
        self.send_releases(&mut events);
        for expired in self.peer.expire(Instant::now()) {
            // A move out that took too long is undone: the guest is taken back, whatever it did.
            if matches!(expired.kind, Asked::UndockOut)
                && self.last_move == Some(expired.req)
                && let Err(e) = self.dock()
            {
                log::info!("the guest was not taken back after its move timed out: {e}");
            }
            events.extend(failed(expired.req, expired.kind, expired.failure));
        }
        while self.exited.is_none() {
            let Ok(received) = self.rx.try_recv() else { break };
            if let Some(inbound) = self.peer.receive::<AnyGuestRequest, AnyGuestNote, Fd>(received) {
                self.take(&mut events, inbound);
            }
        }
        for event in &events {
            match event {
                HostEvent::Modified(modified) => self.work.noted(*modified),
                HostEvent::Saved { req, outcome } => self.work.answered(*req, outcome),
                _ => {}
            }
        }
        events
    }

    /// The guest's unsaved work, as it said and as the host's saves left it (feature `document`).
    pub fn work(&self) -> &GuestWork {
        &self.work
    }

    fn take(&mut self, events: &mut Vec<HostEvent>, inbound: Inbound<AnyGuestRequest, AnyGuestNote, Asked, Fd>) {
        match inbound {
            Inbound::Hello { req, hello } => self.hello(events, req, hello),
            Inbound::Request { req, request: AnyGuestRequest::Commands(request) } => self.guest_command(events, req, request),
            Inbound::Response { req, kind, cancelled, outcome } => {
                // A design the host replaced itself (a newer design.change) is nobody's news; a run
                // its caller cancelled is answered to the caller.
                if cancelled && kind == Asked::Design && outcome.as_ref().is_err_and(|failure| failure.class == Class::Cancelled) {
                    return;
                }
                // A guest that could not open its window stays in the host's surfaces.
                if matches!(kind, Asked::UndockOut) && outcome.is_err() && self.last_move == Some(req) {
                    self.dock_state();
                }
                match answered(req, kind, outcome) {
                    Ok(event) => events.extend(event),
                    Err(e) => {
                        let ended = self.peer.protocol_error(&e);
                        self.take(events, ended);
                    }
                }
            }
            Inbound::Note(AnyGuestNote::Base(note), fds) => self.take_note(events, note, fds),
            Inbound::Note(AnyGuestNote::Undock(undock::GuestNote::Wanted(undock::Wanted { docked })), _) => {
                events.push(HostEvent::UndockWanted { docked });
            }
            Inbound::Note(AnyGuestNote::Undock(undock::GuestNote::Closed(Empty {})), _) => events.push(HostEvent::UndockClosed),
            Inbound::Note(AnyGuestNote::Commands(commands::Note::Changed(changed)), _) => {
                events.push(HostEvent::CommandsChanged { revision: changed.revision });
            }
            Inbound::Note(AnyGuestNote::Mcp(mcp::GuestNote::ToolsChanged(Empty {})), _) => events.push(HostEvent::McpToolsChanged),
            // The feature that holds the request says what a cancel of it stops; the host answers
            // the guest's other requests at once.
            Inbound::Cancel(req) if self.commands.runs(req) => events.push(HostEvent::RunCancelled(req)),
            Inbound::Cancel(req) => log::debug!("the guest cancelled request {req}, already answered"),
            Inbound::Progress(progress) => events.push(HostEvent::Progress(progress)),
            Inbound::Close { req } => {
                if let Err(e) = self.peer.answer(req, Err(Failure::unknown_method(session::CLOSE))) {
                    log::info!("the guest's session.close was not answered: {e}");
                }
            }
            Inbound::Ended { reason, unanswered } => {
                for (req, kind) in unanswered {
                    events.extend(failed(req, kind, session::ended(&reason)));
                }
                self.exited = Some(reason.clone());
                self.undocked = false;
                events.push(HostEvent::Exited(reason));
            }
        }
    }

    /// Answer the guest's `session.hello`: agree the features, or refuse the guest.
    fn hello(&mut self, events: &mut Vec<HostEvent>, req: u64, hello: Hello) {
        let ours: Features = ALL.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
        let agreed = match session::accept(&hello, &ours, DESKTOP_PRESENTATION) {
            Ok(agreed) => agreed,
            Err(failure) => {
                let ended = self.peer.refuse(req, failure);
                return self.take(events, ended);
            }
        };
        let fields = match read_fields::<HelloFields>(&hello.fields) {
            Ok(fields) => fields,
            Err(e) => {
                let ended = self.peer.refuse(req, Failure::bad_params(session::HELLO, e));
                return self.take(events, ended);
            }
        };
        let display = Display {
            size: Size { width: self.config.width, height: self.config.height },
            scale: self.config.pixels_per_point,
            dark: self.config.dark_mode,
            shown: self.shown,
            adapter: Some(self.adapter.clone()),
        };
        let welcome = fields_of(&WelcomeFields { display })
            .map(|fields| Welcome { app: self.config.app.clone(), features: agreed.clone(), fields })
            .and_then(|welcome| self.peer.agree(req, agreed, &welcome));
        if let Err(e) = welcome {
            let ended = self.peer.end(&format!("the host's welcome was not sent: {e}"));
            return self.take(events, ended);
        }
        self.offered = if self.speaks(SURFACES) { fields.parts.unwrap_or_default() } else { Vec::new() };
        let tool_sets = if self.speaks(TOOL_SETS) { fields.tool_sets.unwrap_or_default() } else { Vec::new() };
        // Each feature's state from before the guest said hello.
        self.note(events, HostNote::ToolSetsSet(ToolSets { enabled: self.config.tool_sets.clone() }));
        let offered = &self.offered;
        self.parts.retain(|placed| offered.iter().any(|part| part.role == placed.role));
        let popups = self.speaks(POPUPS);
        let early: Vec<HostNote> = self.parts.iter().map(|placed| placed.note(popups)).collect();
        for note in early {
            self.note(events, note);
        }
        if self.clear.is_some() {
            self.send_resize();
        }
        events.push(HostEvent::Connected { app: hello.app, tool_sets });
    }

    /// The guest lists the host's commands, or runs one.
    fn guest_command(&mut self, events: &mut Vec<HostEvent>, req: u64, request: commands::Request) {
        let answer = match self.commands.take(req, request) {
            Taken::Answer(answer) => answer,
            Taken::Run(run) => return events.push(HostEvent::RunRequested { req, name: run.name, params: run.params, origin: run.origin }),
        };
        if let Err(e) = self.peer.answer(req, answer) {
            let ended = self.peer.end(&format!("the guest stopped listening ({e})"));
            self.take(events, ended);
        }
    }

    fn take_note(&mut self, events: &mut Vec<HostEvent>, note: GuestNote, fds: Vec<Fd>) {
        match note {
            GuestNote::TextureAdded(added) => self.add_texture(events, added, fds),
            GuestNote::TextureRemoved(TextureId { id }) => {
                // A texture on show stays on show until a newer frame: the frame keeps its memory.
                if self.textures.remove(&id).is_none() && !self.unopened.remove(&id) {
                    self.protocol_error(events, &format!("the guest removed texture {id}, which it never added"));
                }
            }
            GuestNote::FrameReady(ready) => self.frame_ready(events, ready),
            GuestNote::FrameRequest(Empty {}) => self.frame_requested = true,
            GuestNote::PopupsShown(shown) => {
                if let Some(placed) = self.parts.iter_mut().find(|placed| placed.role == shown.role) {
                    placed.popups_at = shown.rect;
                }
                events.push(HostEvent::Frame);
            }
            GuestNote::ToolSetsChanged(ToolSets { enabled }) => events.push(HostEvent::ToolSetsChanged(enabled)),
            // A change made after the host's last view is the host's now; one made before it is
            // overtaken by the host's.
            GuestNote::ViewChanged(ViewSet { serial, view }) => {
                if serial == self.view_serial {
                    self.view = Some(view);
                    events.push(HostEvent::View(view));
                }
            }
            GuestNote::Modified(modified) => events.push(HostEvent::Modified(modified.modified)),
            GuestNote::Copied(Clipboard { text }) => events.push(HostEvent::Copied(text)),
            GuestNote::KeyPressed(KeyPressed { action }) => events.push(HostEvent::KeyPressed(action)),
        }
    }

    fn add_texture(&mut self, events: &mut Vec<HostEvent>, added: TextureAdded, fds: Vec<Fd>) {
        let TextureAdded { id, size, handle, .. } = added;
        if self.textures.contains_key(&id) || self.unopened.contains(&id) {
            return self.protocol_error(events, &format!("the guest added texture {id} twice"));
        }
        let Some(child) = &self.child else { return };
        let source = ImportSource { guest: child };
        match surface::import_pool(&self.device, size.width, size.height, &[handle], fds, &source).map(|mut opened| opened.pop()) {
            Ok(Some(texture)) => {
                self.last_key += 1;
                self.textures.insert(id, Imported { key: self.last_key, texture, size, held: false });
            }
            Ok(None) => {
                self.unopened.insert(id);
                events.push(HostEvent::Warning(format!("the guest's texture {id} opened as nothing")));
            }
            Err(e) => {
                self.unopened.insert(id);
                events.push(HostEvent::Warning(format!("could not open the guest's texture {id}: {e}")));
            }
        }
    }

    fn frame_ready(&mut self, events: &mut Vec<HostEvent>, ready: FrameReady) {
        let FrameReady { surface, texture: id, size, camera, .. } = ready;
        if self.unopened.contains(&id) {
            return;
        }
        let Some(texture) = self.textures.get_mut(&id) else {
            return self.protocol_error(events, &format!("the guest named texture {id}, which it never added"));
        };
        if texture.held {
            return self.protocol_error(events, &format!("the guest drew into texture {id}, which the host holds"));
        }
        if size.width == 0 || size.height == 0 || size.width > texture.size.width || size.height > texture.size.height {
            return self.protocol_error(events, "the guest sent a frame larger than its texture");
        }
        texture.held = true;
        let shown = Frame {
            key: texture.key,
            view: texture.texture.view.clone(),
            width: size.width,
            height: size.height,
            texture_width: texture.size.width,
            texture_height: texture.size.height,
            camera,
            texture: id,
        };
        // A part removed since the guest drew it: the texture goes straight back.
        let Some(view) = self.view_mut(surface) else {
            self.release_when_done(id, shown.key);
            return;
        };
        let previous = view.frame.replace(shown);
        if surface == Surface::Panel {
            self.frame_rate.frame(&[]);
            self.panel_fresh |= self.shown;
        }
        if let Some(previous) = previous {
            self.release_when_done(previous.texture, previous.key);
        }
        events.push(HostEvent::Frame);
    }

    /// The guest broke the protocol: the session says so and ends.
    fn protocol_error(&mut self, events: &mut Vec<HostEvent>, reason: &str) {
        let ended = self.peer.protocol_error(reason);
        self.take(events, ended);
    }

    /// Send `note` when its feature was agreed; a failed send ends the session.
    fn note(&mut self, events: &mut Vec<HostEvent>, note: HostNote) {
        if self.undocked && about_surfaces(&note) {
            return;
        }
        if let Err(e) = self.peer.note(&note, Vec::new()) {
            let ended = self.peer.end(&format!("the guest stopped listening ({e})"));
            self.take(events, ended);
        }
    }

    /// [`Host::note`] without anywhere to report a failure; the next `poll` reports the closed
    /// channel.
    fn note_quietly(&mut self, note: HostNote) {
        if self.undocked && about_surfaces(&note) {
            return;
        }
        if let Err(e) = self.peer.note(&note, Vec::new()) {
            log::info!("{} was not sent: {e}", session::Message::name(&note));
        }
    }

    /// Give a texture back to the guest once the host's GPU is done with it. The frames that drew
    /// it have all been submitted by now (it is replaced while the host reads the guest's
    /// messages, before it draws again), so the queue's next "work done" covers the last of them.
    fn release_when_done(&self, id: u32, key: u64) {
        let released = self.released_tx.clone();
        self.queue.on_submitted_work_done(move || {
            let _ = released.send((id, key));
        });
    }

    fn view(&self, surface: Surface) -> Option<&View> {
        match surface {
            Surface::Panel => Some(&self.panel),
            Surface::Part(role) => self.parts.iter().find(|placed| placed.role == role).map(|placed| &placed.view),
            Surface::Popups(role) => self.parts.iter().find(|placed| placed.role == role).map(|placed| &placed.popups),
        }
    }

    fn view_mut(&mut self, surface: Surface) -> Option<&mut View> {
        match surface {
            Surface::Panel => Some(&mut self.panel),
            Surface::Part(role) => self.parts.iter_mut().find(|placed| placed.role == role).map(|placed| &mut placed.view),
            Surface::Popups(role) => self.parts.iter_mut().find(|placed| placed.role == role).map(|placed| &mut placed.popups),
        }
    }

    /// Send `texture.released` for every texture the GPU has finished with that the guest has not
    /// removed meanwhile. Checks the device without waiting, so the queue's callbacks run even in a
    /// host that never polls the device itself.
    fn send_releases(&mut self, events: &mut Vec<HostEvent>) {
        if let Err(e) = self.device.poll(wgpu::PollType::Poll) {
            events.push(HostEvent::Warning(format!("checking the GPU for finished work failed: {e}")));
        }
        while let Ok((id, key)) = self.released_rx.try_recv() {
            let Some(texture) = self.textures.get_mut(&id).filter(|texture| texture.key == key) else { continue };
            texture.held = false;
            self.note(events, HostNote::TextureReleased(TextureId { id }));
        }
    }

    /// The panel's latest finished frame, if the guest has produced one.
    pub fn frame(&self) -> Option<&Frame> {
        self.panel.frame.as_ref()
    }

    /// `surface`'s latest finished frame, if it is shown and the guest has drawn it.
    pub fn frame_of(&self, surface: Surface) -> Option<&Frame> {
        self.view(surface)?.frame.as_ref()
    }

    /// Whether the texture of key `key` ([`Frame::key`]) is still the guest's: a registration of one
    /// that is not can go once its frame is no longer on show.
    pub fn holds_texture(&self, key: u64) -> bool {
        self.textures.values().any(|texture| texture.key == key)
    }

    /// The parts of its interface the guest offered to be drawn on their own (feature `surfaces`).
    pub fn offered_parts(&self) -> &[Part] {
        &self.offered
    }

    /// Show part `role` on its own, at this size (physical pixels) and scale: from its next frame on
    /// the guest draws it into its own textures ([`Host::frame_of`]) and no longer inside the panel.
    /// Cheap to call every frame: it only sends when something changed. Ignored for a part the
    /// guest did not offer, once it has said hello.
    pub fn place_part(&mut self, role: Role, width: u32, height: u32, pixels_per_point: f32) {
        self.place_part_in(role, width, height, pixels_per_point, None);
    }

    /// [`Host::place_part`] with the room its popups may use (feature `popups`): `[x, y, width,
    /// height]` in the part's points from its top-left corner, around it (the host's window).
    pub fn place_part_in(&mut self, role: Role, width: u32, height: u32, pixels_per_point: f32, room: Option<[f32; 4]>) {
        if self.peer.is_running() && !self.offered.iter().any(|part| part.role == role) {
            return;
        }
        let size = (width.max(1), height.max(1), pixels_per_point);
        let serial = self.part_serial.wrapping_add(1);
        match self.parts.iter_mut().find(|placed| placed.role == role) {
            Some(placed) if (placed.size, placed.room) == (size, room) => return,
            Some(placed) => {
                placed.size = size;
                placed.room = room;
                placed.serial = serial;
            }
            None => self.parts.push(Placed { role, serial, size, room, view: View::default(), popups: View::default(), popups_at: None }),
        }
        self.part_serial = serial;
        let popups = self.speaks(POPUPS);
        if let Some(note) = self.parts.iter().find(|placed| placed.role == role).map(|placed| placed.note(popups)) {
            self.note_quietly(note);
        }
    }

    /// Part `role`'s open menus and tooltips (feature `popups`): where they are, in the part's points
    /// from its top-left corner, and their latest frame.
    pub fn popups_of(&self, role: Role) -> Option<([f32; 4], &Frame)> {
        let placed = self.parts.iter().find(|placed| placed.role == role)?;
        Some((placed.popups_at?, placed.popups.frame.as_ref()?))
    }

    /// Stop showing part `role` on its own: the guest draws it inside the panel again.
    pub fn remove_part(&mut self, role: Role) {
        let Some(index) = self.parts.iter().position(|placed| placed.role == role) else { return };
        let placed = self.parts.remove(index);
        for frame in [placed.view.frame, placed.popups.frame].into_iter().flatten() {
            self.release_when_done(frame.texture, frame.key);
        }
        self.note_quietly(HostNote::PartRemoved(PartRemoved { role }));
    }

    /// Forward input for `surface`, already translated into its coordinates, and whether that
    /// surface has the keyboard. Events the protocol does not carry are left out
    /// ([`crate::input::to_note`]).
    pub fn send_input_to(&mut self, surface: Surface, events: Vec<egui::Event>, focused: bool) {
        self.set_focused(surface, focused);
        for event in events {
            if let egui::Event::ModifiersChanged(modifiers) = event {
                self.modifiers = modifiers;
                continue;
            }
            if let Some(note) = crate::input::to_note(surface, &event, self.modifiers) {
                self.note_quietly(note);
            }
        }
    }

    /// Whether `surface` has the keyboard: the guest has it while any of its surfaces does
    /// (`input.focus`). Cheap to call every frame.
    pub fn set_focused(&mut self, surface: Surface, focused: bool) {
        if focused {
            self.focused.insert(surface);
        } else {
            self.focused.remove(&surface);
        }
        let any = !self.focused.is_empty();
        if any != self.focus_sent && self.peer.is_running() {
            self.focus_sent = any;
            self.note_quietly(HostNote::Focus(crate::protocol::Focus { focused: any }));
        }
    }

    /// Whether the guest has the keyboard: the keys go to it, and the host does not act on them
    /// itself (docs/docking-protocol.md, Input).
    pub fn guest_has_keyboard(&self) -> bool {
        self.peer.is_running() && self.shown && !self.focused.is_empty()
    }

    /// The keys the host keeps for itself while the guest has the keyboard: its window's and the
    /// commands it owns (docs/docking-protocol.md, Input). They are not sent to the guest; the host
    /// acts on them. Cheap to call every frame.
    pub fn keep_keys(&mut self, keys: Vec<egui::KeyboardShortcut>) {
        self.kept = keys;
    }

    /// Whether the host keeps `key` pressed with `modifiers` for itself ([`Host::keep_keys`]).
    pub fn keeps(&self, key: egui::Key, modifiers: egui::Modifiers) -> bool {
        crate::input::is_one_of(egui::KeyboardShortcut::new(modifiers, key), &self.kept)
    }

    pub fn is_connected(&self) -> bool {
        self.peer.is_running()
    }

    pub fn has_exited(&self) -> bool {
        self.exited.is_some()
    }

    /// Tell the guest its panel changed size (physical pixels). Cheap to call every frame: it
    /// only sends when something changed.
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

    /// Send `surface.resize` once connected; before, the answer to `session.hello` carries the size.
    fn send_resize(&mut self) {
        if !self.peer.is_running() {
            return;
        }
        self.resize_serial = self.resize_serial.wrapping_add(1);
        let HostConfig { width, height, pixels_per_point, .. } = self.config;
        let resize = Resize { serial: self.resize_serial, size: Size { width, height }, scale: pixels_per_point, clear: self.clear };
        self.note_quietly(HostNote::Resize(resize));
    }

    /// The size last given to the guest, in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Call once at the start of every host frame while the guest runs, its panel shown or not
    /// (not while the window is minimized): when the guest asked for a frame, it is told to draw
    /// now. A guest whose panel is hidden draws only its placed parts, or nothing, in that pass, so
    /// it keeps up with what the host sends it (a design, a view) without drawing its panel.
    pub fn begin_frame(&mut self) {
        if self.frame_requested && self.peer.is_running() && !self.undocked {
            self.frame_requested = false;
            let time_ms = u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX);
            self.note_quietly(HostNote::FrameNext(FrameNext { time_ms }));
        }
    }

    /// Forward input, already translated into the panel's coordinates.
    pub fn send_input(&mut self, events: Vec<egui::Event>, focused: bool) {
        self.send_input_to(Surface::Panel, events, focused);
    }

    pub fn set_tool_sets(&mut self, enabled: Vec<String>) {
        self.config.tool_sets = enabled.clone();
        self.note_quietly(HostNote::ToolSetsSet(ToolSets { enabled }));
    }

    /// Whether the session agreed `feature` (a name such as [`DOCUMENT`]'s) at `version` or later.
    pub fn speaks(&self, feature: (&str, u32)) -> bool {
        self.peer.speaks(feature)
    }

    /// Ask the guest to save its work, as the user just saved in the host. Returns the request's
    /// id, which its [`HostEvent::Saved`] answer carries. No timeout: a save that needs a file
    /// chosen waits for the user. Refused when the guest is not connected or the session did not
    /// agree [`DOCUMENT`].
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
    /// the guest is told to stop. Refused when the guest is not connected or the session did not
    /// agree [`COMMANDS`].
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
    /// its progress [`HostEvent::Progress`]; [`Host::cancel_within`] asks the guest to stop it.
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
        if let Some(changed) = self.commands.publish(commands) {
            self.note_quietly_commands(changed);
        }
    }

    /// Answer the guest's run `req` ([`HostEvent::RunRequested`]) with the command's reply or its
    /// failure. Returns whether it was still open (a cancelled run answered already is not).
    pub fn answer_run(&mut self, req: u64, result: std::result::Result<Value, Failure>) -> Result<bool> {
        self.commands.answered(req);
        self.peer.answer(req, result)
    }

    fn note_quietly_commands(&mut self, note: commands::Note) {
        if let Err(e) = self.peer.note(&note, Vec::new()) {
            log::info!("{} was not sent: {e}", session::Message::name(&note));
        }
    }

    /// Name design `design`, in file `path`, as the guest's geometry (feature `design`):
    /// `design.open` the first time or for another design, `design.change` after, for the same
    /// design changed, in whatever file it is now; a newer `design.change` cancels the one the guest
    /// is still taking. `bodies`: the bodies the user works on (empty: all). Returns the request's
    /// id, which its [`HostEvent::Design`] answer carries. Refused when the guest is not connected
    /// or the session did not agree [`DESIGN`].
    pub fn set_design(&mut self, design: DesignId, path: &str, name: &str, bodies: Vec<String>) -> Result<u64> {
        if self.is_connected() && !self.speaks(DESIGN) {
            return Err(Error("this version of the guest cannot take the host's design".into()));
        }
        let request = design_request(self.design, design, path, name, bodies);
        let change = matches!(request, HostRequest::DesignChange(_));
        let req = self.peer.request(Asked::Design, &request, None)?;
        let older = std::mem::replace(&mut self.design_change, change.then_some(req));
        if let Some(older) = older.filter(|_| change) {
            self.peer.cancel(older)?;
        }
        self.design = Some(design);
        Ok(req)
    }

    /// The host's camera, for the `Layer3d` part (feature `layer3d`). Cheap to call every frame: it
    /// only sends when the camera moved, and only when the session agreed [`LAYER3D`].
    /// Returns the serial the new camera was sent with, when it was sent: its layer frame names it
    /// ([`Frame::camera`]). Sending it grants the guest a frame (as [`Host::begin_frame`] does), so
    /// the layer for a moved camera is drawn at once, with no request in between.
    pub fn set_camera(&mut self, camera: Camera) -> Option<u32> {
        let unchanged = self.camera.is_some_and(|last| Camera { serial: last.serial, ..camera } == last);
        if unchanged || !self.speaks(LAYER3D) {
            return None;
        }
        self.camera_serial = self.camera_serial.wrapping_add(1);
        let camera = Camera { serial: self.camera_serial, ..camera };
        self.camera = Some(camera);
        self.note_quietly(HostNote::Camera(camera));
        self.frame_requested = false;
        Some(self.camera_serial)
    }

    /// Give the guest the host's look (feature `look`) when it differs from the last one sent.
    /// Returns the request's id; `None` when nothing was sent (the same look, or a session that did
    /// not agree [`crate::protocol::LOOK`] or has not started). Cheap to call every frame.
    pub fn set_look(&mut self, look: &Look) -> Option<u64> {
        self.sent.give_look(&mut self.peer, Asked::Look, look)
    }

    /// Give the guest the host's keys for the actions both apps have (feature `keys`) when they
    /// differ from the last ones sent. Returns the request's id; `None` when nothing was sent (the
    /// same keys, or a session that did not agree [`crate::protocol::KEYS`] or has not started).
    pub fn set_keys(&mut self, bindings: &Bindings) -> Option<u64> {
        self.sent.give_keys(&mut self.peer, Asked::Keys, bindings)
    }

    /// Give the guest the host's view (feature `view`), when it differs from the last one sent or
    /// taken from the guest. Returns the `view.set`'s serial; `None` when nothing was sent (the same
    /// view, or a session that did not agree [`VIEW`]).
    pub fn set_view(&mut self, view: ViewState) -> Option<u32> {
        if self.view == Some(view) || !self.speaks(VIEW) {
            return None;
        }
        self.view_serial = self.view_serial.wrapping_add(1);
        self.view = Some(view);
        self.note_quietly(HostNote::ViewSet(ViewSet { serial: self.view_serial, view }));
        Some(self.view_serial)
    }

    /// Wait up to `timeout` for `surface`'s frame drawn from camera `serial` or a later one, taking
    /// in whatever else the guest sends meanwhile (returned, for the caller to handle as `poll`'s).
    /// A host that waits so before drawing its own frame shows the guest's layer and its own view
    /// from one camera: no lag between them, at the cost of the guest's drawing time.
    pub fn wait_for_frame(&mut self, surface: Surface, serial: u32, timeout: Duration) -> Vec<HostEvent> {
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();
        loop {
            events.extend(self.poll());
            let drawn = self.frame_of(surface).is_some_and(|frame| frame.camera.wrapping_sub(serial) < u32::MAX / 2);
            if drawn || self.exited.is_some() || Instant::now() >= deadline {
                return events;
            }
            std::thread::sleep(Duration::from_micros(250));
        }
    }

    /// Whether the host shows the panel (a host that shows only a guest's layer hides it): a
    /// guest with its panel hidden draws only its placed parts. Cheap to call every frame.
    pub fn set_shown(&mut self, shown: bool) {
        if self.shown != shown {
            self.shown = shown;
            // A hidden guest has no keyboard: the next show takes it only with a click.
            if !shown {
                self.focused.clear();
                self.set_focused(Surface::Panel, false);
            }
            self.panel_fresh &= !shown;
            self.note_quietly(HostNote::Shown(Shown { shown }));
        }
    }

    /// Whether the panel has a frame the guest drew since its panel was last shown. Until it has,
    /// its frame on show is the one from before it was hidden (another design, another view), and a
    /// host that can shows its own view in its place ([`crate::ui::GuestPanel::place`]).
    pub fn panel_current(&self) -> bool {
        self.panel_fresh
    }

    /// The host's design is gone (feature `design`); the guest keeps its model.
    pub fn clear_design(&mut self) {
        if self.design.take().is_some() {
            self.note_quietly(HostNote::DesignClose(Empty {}));
        }
    }

    /// Move the guest into a top-level window of its own (feature `undock`), at `rect` in screen
    /// points (`[x, y, width, height]`, where its panel was) or where the window system puts it.
    /// From now until [`Host::dock`] the host shows none of the guest's surfaces and sends nothing
    /// for them: the caller stops showing the panel and its parts. Returns the request's id, which
    /// its [`HostEvent::Undocked`] answer carries. Refused when the session did not agree
    /// [`undock::UNDOCK`].
    pub fn undock(&mut self, rect: Option<[f32; 4]>) -> Result<u64> {
        let req = self.peer.request(Asked::UndockOut, &undock::HostRequest::Out(undock::Out { rect }), Some(MOVE_TIMEOUT))?;
        self.undocked = true;
        self.last_move = Some(req);
        Ok(req)
    }

    /// Take the guest back into the host's surfaces (feature `undock`), which the caller shows
    /// again. Returns the request's id, which its [`HostEvent::Docked`] answer carries.
    pub fn dock(&mut self) -> Result<u64> {
        let req = self.peer.request(Asked::UndockIn, &undock::HostRequest::In(Empty {}), Some(MOVE_TIMEOUT))?;
        self.last_move = Some(req);
        self.dock_state();
        Ok(req)
    }

    /// The guest is in the host's surfaces again: tell it how they are now, which it was not told
    /// while it was out.
    fn dock_state(&mut self) {
        self.undocked = false;
        self.send_resize();
        self.note_quietly(HostNote::Shown(Shown { shown: self.shown }));
        let popups = self.speaks(POPUPS);
        let placed: Vec<HostNote> = self.parts.iter().map(|placed| placed.note(popups)).collect();
        for note in placed {
            self.note_quietly(note);
        }
        if let Some(camera) = self.camera {
            self.note_quietly(HostNote::Camera(camera));
        }
        // The guest leaves its window without the keyboard; the host's next input gives it back.
        self.focused.clear();
        self.focus_sent = false;
    }

    /// Whether the guest is in a window of its own: from [`Host::undock`] until [`Host::dock`], or
    /// until the guest refused to move.
    pub fn is_undocked(&self) -> bool {
        self.undocked
    }

    /// Ask the guest to close (`session.close`). It answers and exits, which `poll` reports as
    /// `Exited`.
    pub fn close(&mut self) {
        if let Err(e) = self.peer.session_request(Asked::Close, session::CLOSE, Some(CLOSE_GRACE)) {
            log::debug!("the guest was not asked to close: {e}");
        }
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

impl Drop for Host {
    /// Never leave a guest running without its host: ask it to close, and give it [`CLOSE_GRACE`]
    /// to keep its work and exit before it is ended, on a thread of its own, so the host's window
    /// goes on at once.
    fn drop(&mut self) {
        let asked = self.peer.is_running();
        if asked {
            self.close();
        }
        let Some(mut child) = self.child.take() else { return };
        let reap = move || {
            let deadline = Instant::now() + if asked { CLOSE_GRACE } else { Duration::ZERO };
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                    _ => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        };
        if let Err(e) = std::thread::Builder::new().name("craft-dock reaper".into()).spawn(reap) {
            log::warn!("the guest could not be given time to close ({e})");
        }
    }
}

/// The host's own identity of a design (feature `design`), opaque here: the same identity is the
/// same design, whatever file holds it now (its own, or a copy of its unsaved changes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesignId(pub u64);

/// What naming `design` in `path` asks of the guest after `last`: a change for the same design,
/// in any file; an open for another.
fn design_request(last: Option<DesignId>, design: DesignId, path: &str, name: &str, bodies: Vec<String>) -> HostRequest {
    if last == Some(design) {
        HostRequest::DesignChange(DesignChange { path: path.to_owned(), bodies })
    } else {
        HostRequest::DesignOpen(DesignOpen { path: path.to_owned(), name: name.to_owned(), bodies })
    }
}

#[cfg(test)]
mod design_tests {
    use super::*;

    /// A saved design edited (now its unsaved copy) and saved again stays one design: each is a
    /// change with its file; another design is an open.
    #[test]
    fn the_same_design_in_another_file_is_a_change() {
        let (saved, copy) = ("/work/part.solidcraft", "/cache/dock/design-7.solidcraft");
        let part = DesignId(7);
        assert!(matches!(design_request(None, part, saved, "part", Vec::new()), HostRequest::DesignOpen(DesignOpen { path, .. }) if path == saved));
        let edited = design_request(Some(part), part, copy, "part", Vec::new());
        assert!(matches!(edited, HostRequest::DesignChange(DesignChange { path, .. }) if path == copy), "an edit moved it to its copy");
        let resaved = design_request(Some(part), part, saved, "part", Vec::new());
        assert!(matches!(resaved, HostRequest::DesignChange(DesignChange { path, .. }) if path == saved), "a save moved it back");
        let other = design_request(Some(part), DesignId(8), saved, "other", Vec::new());
        assert!(
            matches!(other, HostRequest::DesignOpen(DesignOpen { path, name, .. }) if path == saved && name == "other"),
            "another design in the same file"
        );
    }
}
