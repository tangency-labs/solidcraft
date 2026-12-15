//! The guest role: an app running inside another app's panel.
//!
//! A guest has no window. It says `session.hello`, opens a wgpu device on the host's GPU, creates a
//! small pool of shared textures for each of its surfaces (the panel, and each part the host placed
//! on its own), adds each to the host, and for each frame draws into a free one and tells the host
//! it is ready. The session ([`Peer`]) numbers, answers, cancels and gates the messages.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::commands::{self, CommandSpec, Origin, Taken};
use crate::envelope::{Class, Envelope, Failure, Progress};
use crate::input::Translator;
use crate::mcp;
use crate::protocol::{
    AdapterId, AnyHostNote, AnyHostRequest, CLIPBOARD, Clipboard, DesignChange, DesignOpen, FRAMES, Format, FrameNext, FrameReady, GuestNote,
    HelloFields, HostNote, HostRequest, LookSet, Modified, POPUPS, Part, PartPlaced, PartRemoved, PopupsShown, Resize, Role, SURFACES, SaveOutcome,
    Shown, Size, Surface, TOOL_SETS, TextureAdded, TextureId, ToolSet, ToolSets, ViewSet, WelcomeFields, codes, fields_of, read_fields,
};
use crate::session::{self, AppInfo, CORE, Empty, Features, Hello, Inbound, NoteSender, Peer, Reason, Welcome};
use crate::surface::{self, POOL_SIZE, SharedTexture};
use crate::transport::desktop::{self, Fd, Sender};
use crate::transport::{MessageReceiver, Received};
use crate::undock;
use crate::{Error, Result};

/// What the host asked for since the last call to [`Guest::wait`].
#[derive(Debug)]
pub enum GuestEvent {
    /// The panel changed size, or the part of it the host leaves uncovered (`clear`, in the
    /// panel's points; `None`: all of it); the texture pool has already been replaced.
    Resized {
        clear: Option<[f32; 4]>,
    },
    Input {
        events: Vec<egui::Event>,
        focused: bool,
        /// The surface the input is for, in its coordinates.
        surface: Surface,
    },
    ToolSets(Vec<String>),
    /// The host is starting a frame that shows us: draw now (the answer to [`Guest::request_frame`]).
    FrameNext,
    /// The host asked us to close (answer with [`Guest::closed`] once the work is kept), or it is
    /// gone. Either way: save recovery state and exit.
    Close,
    /// The user saved in the host: save too, and answer with [`Guest::saved`] (feature `document`).
    Save {
        req: u64,
    },
    /// The host now shows part `role` on its own, or changed its size; its textures are ready
    /// (feature `surfaces`).
    PartPlaced(Role),
    /// The host no longer shows part `role` on its own: draw it inside the panel again.
    PartRemoved(Role),
    /// Run command `command` of the app's catalogue with `params` and answer with [`Guest::ran`]
    /// (feature `commands`).
    Run {
        req: u64,
        command: String,
        params: Value,
        origin: Option<Origin>,
        /// The folders the caller's files are kept to; `None`: not confined.
        roots: Option<Vec<String>>,
    },
    /// The host named its design as the geometry, or closed it; answer an opened or changed one with
    /// [`Guest::design_answer`] (feature `design`).
    Design(crate::design::DesignRequest),
    /// The host's camera moved (feature `layer3d`); it grants a frame, as `FrameNext` does.
    Camera(crate::protocol::Camera),
    /// The host shows the panel, or hides it: a hidden panel is not drawn.
    Shown(bool),
    /// The host's view (feature `view`): the app's viewport shows it.
    View(crate::protocol::ViewState),
    /// The host's look, request `req`: the app takes it as its own (feature `look`).
    Look {
        req: u64,
        look: crate::protocol::Look,
    },
    /// The host no longer wants the answer to request `req`: one not handed to the app yet is
    /// answered [`Guest::cancelled`].
    Cancel(u64),
    /// The same for a run of the app's commands, which the app stops when it has it already.
    CancelRun(u64),
    /// The host moves the guest into a window of its own at `rect` (screen points), request `req`
    /// (feature `undock`); answer with [`Guest::undock_answer`] once the window shows.
    UndockOut {
        req: u64,
        rect: Option<[f32; 4]>,
    },
    /// The host takes the guest back into its surfaces, request `req`; answer with
    /// [`Guest::undock_answer`] once the first frame for them is ready.
    UndockIn {
        req: u64,
    },
    /// Another thread woke the guest ([`Guest::waker`]): the app has work for its window.
    Wake,
}

/// The device a guest asks for when its app needs nothing beyond wgpu's defaults.
pub fn default_device(_: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor { label: Some("craft-dock guest"), ..Default::default() }
}

/// What device to ask the GPU for, given the adapter: the same function eframe's
/// `WgpuSetupCreateNew::device_descriptor` holds, so an app passes its window's own.
pub type DeviceDescriptor = std::sync::Arc<dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> + Send + Sync>;

/// The channel's sending half, shared by the guest's session and its GPU waiter's [`NoteSender`].
type Shared = Arc<Mutex<Sender>>;

/// What the guest's loop waits for: the host's messages, what its tool calls say from their own
/// threads (feature `mcp`), and wake-ups from the app's other threads.
enum Inbox {
    Host(Received<Envelope, Fd>),
    Mcp(mcp::Event),
    Wake,
}

/// The sending end of the guest's inbox: each item queued wakes the runner as well, once it has a
/// waker ([`Guest::wake_with`]: its own window's event loop).
#[derive(Clone)]
struct Post {
    tx: mpsc::Sender<Inbox>,
    wake: Arc<OnceLock<WakeFn>>,
}

impl Post {
    fn send(&self, item: Inbox) {
        // The guest holds the receiving end as long as it lives; a send after it went goes nowhere.
        let _ = self.tx.send(item);
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }
}

/// Wakes [`Guest::wait`] from another thread, which then returns [`GuestEvent::Wake`].
#[derive(Clone)]
pub struct Waker(Post);

impl Waker {
    pub fn wake(&self) {
        self.0.send(Inbox::Wake);
    }
}

/// One surface's shared textures and the size the host shows it at.
struct Pool {
    surface: Surface,
    textures: Vec<SharedTexture>,
    /// Each texture's id, as the host knows it.
    ids: Vec<u32>,
    /// Keeps platform share handles open for as long as the textures are in use.
    _keep: Option<surface::ExportedPool>,
    /// A texture is busy from `present` until the host releases it.
    busy: Vec<bool>,
    /// The size of the pool's textures, at least the surface's (see [`pool_size_for`]).
    texture_width: u32,
    texture_height: u32,
    /// When the surface last changed size (or appeared): once it has held its size for
    /// [`TRIM_AFTER`], larger textures are swapped for ones of exactly its size.
    resized_at: Option<Instant>,
    /// The surface's size in physical pixels: what a frame fills, from the textures' top-left.
    width: u32,
    height: u32,
    pixels_per_point: f32,
    /// The serial of the `surface.resize` or `part.placed` this size came with.
    size_for: u32,
    /// A placed part's room, where its popups may go (`part.placed`); on a part's popups, where
    /// they are now. In the part's points.
    room: Option<[f32; 4]>,
}

impl Pool {
    fn new(surface: Surface, width: u32, height: u32, pixels_per_point: f32) -> Self {
        Self {
            surface,
            textures: Vec::new(),
            ids: Vec::new(),
            _keep: None,
            busy: Vec::new(),
            texture_width: 0,
            texture_height: 0,
            resized_at: Some(Instant::now()),
            width: width.max(1),
            height: height.max(1),
            pixels_per_point,
            size_for: 0,
            room: None,
        }
    }

    /// Take a new size. Returns whether the textures must be replaced: most resizes stay inside
    /// them (the next frame just fills more or less of them); new ones only when the surface
    /// outgrows them, or shrinks to well under them.
    fn resize(&mut self, width: u32, height: u32, pixels_per_point: f32, max: u32) -> bool {
        self.width = width.clamp(1, max);
        self.height = height.clamp(1, max);
        self.pixels_per_point = pixels_per_point;
        self.resized_at = Some(Instant::now());
        let fits = |side: u32, texture: u32| side <= texture && pool_size_for(side) >= texture;
        !(fits(self.width, self.texture_width) && fits(self.height, self.texture_height))
    }

    fn trim_due(&self) -> Option<Instant> {
        let larger = (self.texture_width, self.texture_height) != (self.width, self.height);
        self.resized_at.filter(|_| larger).map(|at| at + TRIM_AFTER)
    }
}

/// Whether the guest has the keyboard, and the surface its keys go to: the keyboard belongs to the
/// guest as a whole, and goes to the surface the pointer last pressed in.
#[derive(Default)]
struct FocusAndKeys {
    focused: bool,
    keys_to: Surface,
}

/// What a request the guest sent was: its hello, the only one it sends.
#[derive(Clone, Copy, Debug)]
enum Asked {
    Hello,
}

/// Wakes whatever the runner waits on besides the guest's inbox.
type WakeFn = Box<dyn Fn() + Send + Sync>;

pub struct Guest {
    peer: Peer<Shared, Asked>,
    /// What goes to the host in the order the GPU finishes it: frames once drawn, and the removal of
    /// textures after the frames drawn into them.
    gpu_waiter: mpsc::Sender<Queued>,
    /// How long the last announced frame took on the GPU, from its submission (microseconds).
    gpu_time_us: Arc<AtomicU64>,
    rx: mpsc::Receiver<Inbox>,
    /// The other end of `rx`, for the host's channel, the guest's tool calls and its wakers.
    inbox: Post,
    /// The tools the guest serves (feature `mcp`), once the app gave them.
    mcp: Option<mcp::Served>,
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The panel's textures and size: the guest's whole interface, less the placed parts.
    panel: Pool,
    /// The parts the host placed on their own, each with its own textures and size.
    parts: Vec<Pool>,
    /// The last texture id given.
    last_texture: u32,
    pub dark_mode: bool,
    /// Who the host is, from its answer to `session.hello`.
    pub host: AppInfo,
    /// The serial of the host's newest camera (feature `layer3d`).
    camera: u32,
    /// The serial of the last host view taken (feature `view`).
    view: u32,
    /// Whether the host shows the panel.
    panel_shown: bool,
    /// The `session.close` request, once the host sent it.
    close_request: Option<u64>,
    /// The host's input as egui events.
    translator: Translator,
    focus: FocusAndKeys,
    closed: bool,
    /// The host's end of the channel closed (it exited or crashed), as opposed to a `session.close`.
    host_gone: bool,
    /// The app's side of feature `commands`: its catalogue and the host's runs of it.
    commands: commands::Side,
    /// The newest progress on each of the host's open requests not sent yet: the session sends
    /// at most [`crate::envelope::PROGRESS_PER_SECOND`] a second for one request.
    progress: HashMap<u64, Progress>,
}

impl Guest {
    /// Connect to the host that started this process and complete the handshake.
    pub fn connect(app: &AppInfo, tool_sets: Vec<ToolSet>) -> Result<Guest> {
        Self::connect_with_device(app, tool_sets, &default_device)
    }

    /// [`Guest::connect`], opening the device `device` describes: an app whose drawing needs GPU
    /// features or limits beyond the defaults passes its window's own description.
    pub fn connect_with_device(
        app: &AppInfo,
        tool_sets: Vec<ToolSet>,
        device: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
    ) -> Result<Guest> {
        Self::connect_with(app, tool_sets, &[], Vec::new(), device)
    }

    /// [`Guest::connect_with_device`], listing in `session.hello` the `features` the app speaks
    /// beyond what every guest does (`core`, `frames`, `tool_sets`, `clipboard`), such as
    /// [`crate::protocol::DOCUMENT`], and which `parts` of its interface it can draw on their own
    /// (feature `surfaces`).
    pub fn connect_with(
        app: &AppInfo,
        tool_sets: Vec<ToolSet>,
        features: &[(&str, u32)],
        parts: Vec<Part>,
        device: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
    ) -> Result<Guest> {
        let (tx, receiver) = desktop::connect_to_host()?;
        let (forward, rx) = mpsc::channel();
        let inbox = Post { tx: forward, wake: Arc::new(OnceLock::new()) };
        let forward = inbox.clone();
        receiver.listen(move |received: Received<Envelope, Fd>| {
            if let Received::Closed(reason) | Received::Malformed(reason) = &received {
                log::info!("host channel closed: {reason}");
            }
            forward.send(Inbox::Host(received));
        })?;

        let features: Features =
            [CORE, FRAMES, TOOL_SETS, CLIPBOARD].iter().chain(features).map(|(name, version)| ((*name).to_owned(), *version)).collect();
        let parts = session::speaks(&features, SURFACES).then_some(parts);
        let fields = fields_of(&HelloFields { tool_sets: Some(tool_sets), parts })?;
        let hello = Hello { protocol: session::PROTOCOL, app: app.clone(), features, token: None, fields };
        // Nothing but the host's messages reaches the inbox before the session starts.
        let from_host = || match rx.recv() {
            Ok(Inbox::Host(received)) => Some(received),
            Ok(Inbox::Mcp(_) | Inbox::Wake) | Err(_) => None,
        };
        let (peer, Welcome { app: host, fields, .. }) = Peer::hello(Arc::new(Mutex::new(tx)), Asked::Hello, &hello, from_host)?;
        let WelcomeFields { display } = read_fields(&fields).map_err(|e| Error(format!("the host's answer to session.hello: {e}")))?;
        let wanted = display.adapter.ok_or_else(|| Error("the host named no GPU to draw on".into()))?;

        let (instance, adapter, device, queue) = open_device(&wanted, device)?;

        let gpu_time_us = Arc::new(AtomicU64::new(0));
        let notes = peer.note_sender().ok_or_else(|| Error("the session did not start".into()))?;
        let gpu_waiter = spawn_gpu_waiter(device.clone(), notes, gpu_time_us.clone())?;

        let mut guest = Guest {
            peer,
            gpu_waiter,
            gpu_time_us,
            rx,
            inbox,
            mcp: None,
            instance,
            adapter,
            device,
            queue,
            panel: Pool::new(Surface::Panel, display.size.width, display.size.height, display.scale),
            parts: Vec::new(),
            last_texture: 0,
            dark_mode: display.dark,
            host,
            camera: 0,
            view: 0,
            panel_shown: display.shown,
            close_request: None,
            translator: Translator::default(),
            focus: FocusAndKeys::default(),
            closed: false,
            host_gone: false,
            commands: commands::Side::default(),
            progress: HashMap::new(),
        };
        guest.new_pool(Surface::Panel, false)?;
        Ok(guest)
    }

    /// Have everything queued for [`Guest::wait`] (the host's messages, tool calls' events, wake-ups)
    /// call `wake`, for a runner that waits on something else as well (its own window's event
    /// loop). Set once.
    pub fn wake_with(&self, wake: impl Fn() + Send + Sync + 'static) -> Result<()> {
        self.inbox.wake.set(Box::new(wake)).map_err(|_| Error("the guest already has a waker".into()))
    }

    /// Whether the session agreed `feature` at its version or a later one.
    pub fn speaks(&self, feature: (&str, u32)) -> bool {
        self.peer.speaks(feature)
    }

    fn pool(&self, surface: Surface) -> Option<&Pool> {
        match surface {
            Surface::Panel => Some(&self.panel),
            Surface::Part(_) | Surface::Popups(_) => self.parts.iter().find(|pool| pool.surface == surface),
        }
    }

    fn pool_mut(&mut self, surface: Surface) -> Option<&mut Pool> {
        match surface {
            Surface::Panel => Some(&mut self.panel),
            Surface::Part(_) | Surface::Popups(_) => self.parts.iter_mut().find(|pool| pool.surface == surface),
        }
    }

    /// Create a pool for `surface`'s current size and add its textures to the host: with room to
    /// grow while the surface is being resized, or `exact`ly its size once it has settled. The old
    /// pool's textures are removed after the frames still on their way in them; one the host still
    /// shows stays valid on its side, which holds its own reference to that memory.
    fn new_pool(&mut self, surface: Surface, exact: bool) -> Result<()> {
        let max = self.device.limits().max_texture_dimension_2d;
        let Some(pool) = self.pool(surface) else { return Err(Error(format!("no surface {surface:?}"))) };
        let (width, height) =
            if exact { (pool.width, pool.height) } else { (pool_size_for(pool.width).min(max), pool_size_for(pool.height).min(max)) };
        let mut exported = surface::export_pool(&self.device, width, height, POOL_SIZE)?;
        // One descriptor per texture where they exist (Linux), none elsewhere.
        let mut fds = std::mem::take(&mut exported.fds).into_iter();
        let mut ids = Vec::with_capacity(exported.handles.len());
        for handle in exported.handles.clone() {
            self.last_texture = self.last_texture.wrapping_add(1);
            let id = self.last_texture;
            let added = TextureAdded { id, size: Size { width, height }, format: Format::Bgra8Unorm, handle };
            self.peer.note(&GuestNote::TextureAdded(added), fds.next().into_iter().collect())?;
            ids.push(id);
        }
        let Some(pool) = self.pool_mut(surface) else { return Err(Error(format!("no surface {surface:?}"))) };
        let old = std::mem::replace(&mut pool.ids, ids);
        pool.texture_width = width;
        pool.texture_height = height;
        pool.textures = std::mem::take(&mut exported.textures);
        pool.busy = vec![false; pool.textures.len()];
        pool._keep = Some(exported);
        self.remove_textures(old)
    }

    /// Remove textures `ids` from the host, after the frames queued in them.
    fn remove_textures(&self, ids: Vec<u32>) -> Result<()> {
        for id in ids {
            let removed = GuestNote::TextureRemoved(TextureId { id });
            self.gpu_waiter.send(Queued::Note(removed)).map_err(|_| Error("the GPU waiter thread has stopped".into()))?;
        }
        Ok(())
    }

    /// Wait up to `timeout` for the host, then return everything it sent.
    pub fn wait(&mut self, timeout: Duration) -> Vec<GuestEvent> {
        let mut events = Vec::new();
        if self.closed {
            events.push(GuestEvent::Close);
            return events;
        }
        let mut next = match self.rx.recv_timeout(timeout) {
            Ok(item) => Some(item),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            // The guest holds a sender itself: the inbox cannot disconnect.
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Inbox::Host(Received::Closed("the channel's reader stopped".into()))),
        };
        while let Some(item) = next {
            match item {
                Inbox::Host(received) => {
                    if let Some(inbound) = self.peer.receive::<AnyHostRequest, AnyHostNote, Fd>(received) {
                        self.take(&mut events, inbound);
                    }
                }
                Inbox::Mcp(event) => self.mcp_event(&mut events, event),
                Inbox::Wake => events.push(GuestEvent::Wake),
            }
            if self.closed {
                break;
            }
            next = self.rx.try_recv().ok();
        }
        // Progress the session held back goes when it may, also while no pass runs.
        if let Err(e) = self.flush_progress() {
            log::info!("progress was not sent: {e}");
        }
        events
    }

    fn take(&mut self, events: &mut Vec<GuestEvent>, inbound: Inbound<AnyHostRequest, AnyHostNote, Asked, Fd>) {
        match inbound {
            Inbound::Request { req, request: AnyHostRequest::Commands(request) } => match self.commands.take(req, request) {
                Taken::Answer(answer) => {
                    if let Err(e) = self.answer(req, answer) {
                        log::info!("the host's {req} was not answered: {e}");
                    }
                }
                Taken::Run(run) => events.push(GuestEvent::Run { req, command: run.name, params: run.params, origin: run.origin, roots: run.roots }),
            },
            Inbound::Request { req, request: AnyHostRequest::Undock(undock::HostRequest::Out(undock::Out { rect })) } => {
                events.push(GuestEvent::UndockOut { req, rect });
            }
            Inbound::Request { req, request: AnyHostRequest::Undock(undock::HostRequest::In(Empty {})) } => events.push(GuestEvent::UndockIn { req }),
            Inbound::Request { req, request: AnyHostRequest::Base(request) } => events.push(match request {
                HostRequest::Save(Empty {}) => GuestEvent::Save { req },
                HostRequest::DesignOpen(DesignOpen { path, name, bodies }) => {
                    GuestEvent::Design(crate::design::DesignRequest::Opened { req, path, name, bodies })
                }
                HostRequest::DesignChange(DesignChange { path, bodies }) => {
                    GuestEvent::Design(crate::design::DesignRequest::Changed { req, path, bodies })
                }
                HostRequest::LookSet(LookSet { look }) => GuestEvent::Look { req, look },
            }),
            Inbound::Request { req, request: AnyHostRequest::Mcp(mcp::HostRequest::Tools(Empty {})) } => {
                let listed = match &self.mcp {
                    Some(served) => Ok(serde_json::json!({"tools": served.list().tools})),
                    None => Err(no_tools()),
                };
                self.answer_or_close(events, req, listed);
            }
            Inbound::Request { req, request: AnyHostRequest::Mcp(mcp::HostRequest::Call(call)) } => {
                let inbox = self.inbox.clone();
                let events_of_call: Arc<dyn Fn(mcp::Event) + Send + Sync> = Arc::new(move |event| {
                    inbox.send(Inbox::Mcp(event));
                });
                let started = match &mut self.mcp {
                    Some(served) => served.start(req, call, events_of_call),
                    None => Err(no_tools()),
                };
                if let Err(failure) = started {
                    self.answer_or_close(events, req, Err(failure));
                }
            }
            Inbound::Note(AnyHostNote::Base(note), _) => self.take_note(events, note),
            // The guest runs none of the host's commands: a change of the host's catalogue is not
            // its news.
            Inbound::Note(AnyHostNote::Commands(commands::Note::Changed(_)), _) => {}
            // The feature that holds the request says what a cancel of it stops.
            Inbound::Cancel(req) if self.mcp.as_mut().is_some_and(|served| served.cancel(req)) => {}
            Inbound::Cancel(req) if self.commands.runs(req) => events.push(GuestEvent::CancelRun(req)),
            Inbound::Cancel(req) => events.push(GuestEvent::Cancel(req)),
            Inbound::Response { kind: Asked::Hello, .. } | Inbound::Progress(_) | Inbound::Hello { .. } => {}
            Inbound::Close { req } => {
                self.close_request = Some(req);
                self.close(events);
            }
            Inbound::Ended { reason, .. } => {
                log::info!("the session ended: {reason}");
                self.host_gone = true;
                self.close(events);
            }
        }
    }

    fn take_note(&mut self, events: &mut Vec<GuestEvent>, note: HostNote) {
        let max = self.device.limits().max_texture_dimension_2d;
        match note {
            HostNote::Resize(Resize { serial, size, scale, clear }) => {
                self.panel.size_for = serial;
                if self.panel.resize(size.width, size.height, scale, max)
                    && let Err(e) = self.new_pool(Surface::Panel, false)
                {
                    log::error!("could not resize the shared textures: {e}");
                    return self.crash(events);
                }
                events.push(GuestEvent::Resized { clear });
            }
            HostNote::PartPlaced(PartPlaced { role, serial, size, scale, room }) => {
                let surface = Surface::Part(role);
                let replace = match self.pool_mut(surface) {
                    Some(pool) => {
                        pool.room = room;
                        pool.size_for = serial;
                        pool.resize(size.width, size.height, scale, max)
                    }
                    None => {
                        let mut pool = Pool::new(surface, size.width.clamp(1, max), size.height.clamp(1, max), scale);
                        pool.room = room;
                        pool.size_for = serial;
                        self.parts.push(pool);
                        true
                    }
                };
                if replace && let Err(e) = self.new_pool(surface, false) {
                    log::error!("could not make the textures of part {role:?}: {e}");
                    return self.crash(events);
                }
                events.push(GuestEvent::PartPlaced(role));
            }
            HostNote::PartRemoved(PartRemoved { role }) => {
                let of_part = |surface: Surface| matches!(surface, Surface::Part(r) | Surface::Popups(r) if r == role);
                let (removed, kept): (Vec<Pool>, Vec<Pool>) = std::mem::take(&mut self.parts).into_iter().partition(|pool| of_part(pool.surface));
                self.parts = kept;
                // Keys went to the part; they go to the panel now.
                if of_part(self.focus.keys_to) {
                    self.focus.keys_to = Surface::Panel;
                }
                if let Err(e) = self.remove_textures(removed.into_iter().flat_map(|pool| pool.ids).collect()) {
                    log::error!("could not remove the textures of part {role:?}: {e}");
                    return self.crash(events);
                }
                events.push(GuestEvent::PartRemoved(role));
            }
            HostNote::TextureReleased(TextureId { id }) => {
                let pools = std::iter::once(&mut self.panel).chain(self.parts.iter_mut());
                if let Some((pool, index)) = pools.filter_map(|pool| pool.ids.iter().position(|of| *of == id).map(|index| (pool, index))).next()
                    && let Some(busy) = pool.busy.get_mut(index)
                {
                    *busy = false;
                }
            }
            HostNote::Pointer(input) => {
                if matches!(input.event, crate::protocol::PointerEvent::Button { pressed: true, .. }) {
                    self.focus.keys_to = input.surface;
                }
                let input_events = self.translator.pointer(&input);
                events.push(GuestEvent::Input { events: input_events, focused: self.focus.focused, surface: input.surface });
            }
            HostNote::Key(input) => {
                let input_events = self.translator.key(&input);
                events.push(GuestEvent::Input { events: input_events, focused: self.focus.focused, surface: self.focus.keys_to });
            }
            HostNote::Text(input) => {
                let event = self.translator.text(&input);
                events.push(GuestEvent::Input { events: vec![event], focused: self.focus.focused, surface: self.focus.keys_to });
            }
            HostNote::Paste(Clipboard { text }) => {
                let event = egui::Event::Paste(text);
                events.push(GuestEvent::Input { events: vec![event], focused: self.focus.focused, surface: self.focus.keys_to });
            }
            HostNote::Focus(focus) => {
                self.focus.focused = focus.focused;
                events.push(GuestEvent::Input { events: Vec::new(), focused: focus.focused, surface: self.focus.keys_to });
            }
            HostNote::ToolSetsSet(ToolSets { enabled }) => events.push(GuestEvent::ToolSets(enabled)),
            HostNote::FrameNext(FrameNext { .. }) => events.push(GuestEvent::FrameNext),
            HostNote::DesignClose(Empty {}) => events.push(GuestEvent::Design(crate::design::DesignRequest::Closed)),
            HostNote::Camera(camera) => {
                self.camera = camera.serial;
                events.push(GuestEvent::Camera(camera));
            }
            HostNote::ViewSet(ViewSet { serial, view }) => {
                self.view = serial;
                events.push(GuestEvent::View(view));
            }
            HostNote::Shown(Shown { shown }) => {
                self.panel_shown = shown;
                events.push(GuestEvent::Shown(shown));
            }
        }
    }

    fn close(&mut self, events: &mut Vec<GuestEvent>) {
        self.closed = true;
        events.push(GuestEvent::Close);
    }

    /// The guest could not go on (its textures failed): it says so and closes.
    fn crash(&mut self, events: &mut Vec<GuestEvent>) {
        self.peer.goodbye(Reason::Crashed);
        self.host_gone = true;
        self.close(events);
    }

    /// What one of the guest's tool calls said from its thread (feature `mcp`).
    fn mcp_event(&mut self, events: &mut Vec<GuestEvent>, event: mcp::Event) {
        match event {
            mcp::Event::Progress(progress) => self.progress(progress),
            mcp::Event::Done { req, outcome } => {
                if let Some(served) = &mut self.mcp {
                    served.finished(req);
                }
                self.answer_or_close(events, req, outcome);
            }
        }
    }

    /// [`Guest::answer`]; a host that stopped listening closes the guest.
    fn answer_or_close(&mut self, events: &mut Vec<GuestEvent>, req: u64, outcome: std::result::Result<Value, Failure>) {
        if let Err(e) = self.answer(req, outcome) {
            log::info!("the host stopped listening: {e}");
            self.host_gone = true;
            self.close(events);
        }
    }

    /// Serve the app's MCP tools to the host (feature `mcp`).
    pub fn serve_mcp(&mut self, tools: Arc<dyn mcp::Tools>) {
        self.mcp = Some(mcp::Served::new(tools));
    }

    /// The app's tools changed (feature `mcp`): the host lists them again.
    pub fn mcp_tools_changed(&mut self) -> Result<()> {
        self.peer.note(&mcp::GuestNote::ToolsChanged(Empty {}), Vec::new()).map(|_| ())
    }

    /// Wakes [`Guest::wait`] from another thread.
    pub fn waker(&self) -> Waker {
        Waker(self.inbox.clone())
    }

    /// Answer the host's open request `req`; one answered already (cancelled) is not answered again.
    fn answer(&mut self, req: u64, outcome: std::result::Result<Value, Failure>) -> Result<()> {
        self.commands.answered(req);
        if !self.peer.answer(req, outcome)? {
            log::warn!("request {req} is not open: its answer is dropped");
        }
        Ok(())
    }

    /// Whether the host's end of the channel has closed: there is nobody left to draw for.
    pub fn host_gone(&self) -> bool {
        self.host_gone
    }

    /// The parts the host shows on their own now.
    pub fn placed_parts(&self) -> Vec<Role> {
        self.parts
            .iter()
            .filter_map(|pool| match pool.surface {
                Surface::Part(role) => Some(role),
                Surface::Panel | Surface::Popups(_) => None,
            })
            .collect()
    }

    /// Where placed part `role`'s popups may go, in its points (`part.placed`'s `room`, feature
    /// `popups`): the part alone when the host gave none.
    pub fn room_of(&self, role: Role) -> Option<[f32; 4]> {
        let pool = self.pool(Surface::Part(role))?;
        let part = [0.0, 0.0, pool.width as f32 / pool.pixels_per_point, pool.height as f32 / pool.pixels_per_point];
        Some(pool.room.unwrap_or(part))
    }

    /// Part `role`'s popups now cover `rect` (in its points; `None`: none is open): tell the host
    /// when that changed, and have textures of that size ready on `Surface::Popups(role)`.
    pub fn show_popups(&mut self, role: Role, rect: Option<[f32; 4]>) -> Result<()> {
        if !self.speaks(POPUPS) {
            return Ok(());
        }
        let surface = Surface::Popups(role);
        let shown = self.pool(surface).and_then(|pool| pool.room);
        if let Some([_, _, w, h]) = rect {
            let max = self.device.limits().max_texture_dimension_2d;
            let pixels_per_point = self.pool(Surface::Part(role)).map_or(1.0, |pool| pool.pixels_per_point);
            let (width, height) = ((w * pixels_per_point).ceil().max(1.0) as u32, (h * pixels_per_point).ceil().max(1.0) as u32);
            let replace = match self.pool_mut(surface) {
                Some(pool) => pool.resize(width, height, pixels_per_point, max),
                None => {
                    self.parts.push(Pool::new(surface, width.clamp(1, max), height.clamp(1, max), pixels_per_point));
                    true
                }
            };
            if replace {
                self.new_pool(surface, false)?;
            }
        }
        if rect != shown {
            if let Some(pool) = self.pool_mut(surface) {
                pool.room = rect;
            }
            self.peer.note(&GuestNote::PopupsShown(PopupsShown { role, rect }), Vec::new())?;
        }
        Ok(())
    }

    /// `surface`'s size in physical pixels and its pixels per point, if it is shown.
    pub fn size_of(&self, surface: Surface) -> Option<(u32, u32, f32)> {
        self.pool(surface).map(|pool| (pool.width, pool.height, pool.pixels_per_point))
    }

    /// The panel's size in physical pixels and its pixels per point.
    pub fn size(&self) -> (u32, u32, f32) {
        (self.panel.width, self.panel.height, self.panel.pixels_per_point)
    }

    /// The size of the textures `surface`'s frames are drawn into, at least the surface's.
    pub fn texture_size_of(&self, surface: Surface) -> Option<(u32, u32)> {
        self.pool(surface).map(|pool| (pool.texture_width, pool.texture_height))
    }

    /// The size of the textures the panel's frames are drawn into, at least the panel's.
    pub fn texture_size(&self) -> (u32, u32) {
        (self.panel.texture_width, self.panel.texture_height)
    }

    /// A texture of `surface` that is free to draw the next frame into, if the host has released one.
    pub fn acquire_on(&self, surface: Surface) -> Option<usize> {
        self.pool(surface)?.busy.iter().position(|busy| !busy)
    }

    /// A panel texture that is free to draw the next frame into, if the host has released one.
    pub fn acquire(&self) -> Option<usize> {
        self.acquire_on(Surface::Panel)
    }

    /// The render target of `surface`'s texture `index`.
    pub fn view_on(&self, surface: Surface, index: usize) -> Option<&wgpu::TextureView> {
        self.pool(surface)?.textures.get(index).map(|texture| &texture.view)
    }

    /// The render target of panel texture `index`.
    pub fn view(&self, index: usize) -> &wgpu::TextureView {
        &self.panel.textures[index].view
    }

    /// Hand a drawn frame of `surface` to the host: `submission` is what `queue.submit` returned for it.
    ///
    /// Returns at once. The GPU waiter thread sends `frame.ready` when that submission's work is
    /// done, so the host never samples a half-drawn texture and this thread does not wait for the
    /// GPU: it goes on with input and the next frame while the GPU draws this one. The texture is
    /// busy from here until the host releases it.
    pub fn present_on(&mut self, surface: Surface, index: usize, submission: wgpu::SubmissionIndex) -> Result<()> {
        self.present_framed(surface, index, submission, 0)
    }

    fn present_framed(&mut self, surface: Surface, index: usize, submission: wgpu::SubmissionIndex, camera: u32) -> Result<()> {
        let Some(pool) = self.pool_mut(surface) else { return Err(Error(format!("no surface {surface:?}"))) };
        let (Some(slot), Some(id)) = (pool.busy.get_mut(index), pool.ids.get(index)) else {
            return Err(Error(format!("no texture {index} on {surface:?}")));
        };
        *slot = true;
        let ready = FrameReady { surface, texture: *id, size: Size { width: pool.width, height: pool.height }, size_for: pool.size_for, camera };
        let frame = Queued::Frame { submission, at: Instant::now(), ready: GuestNote::FrameReady(ready) };
        self.gpu_waiter.send(frame).map_err(|_| Error("the GPU waiter thread has stopped".into()))
    }

    /// [`Guest::present_on`] a `Layer3d` frame drawn from camera `camera` (its serial).
    pub fn present_layer(&mut self, index: usize, submission: wgpu::SubmissionIndex, camera: u32) -> Result<()> {
        self.present_framed(Surface::Part(Role::Layer3d), index, submission, camera)
    }

    /// The serial of the host's newest camera, to name the layer frame drawn from it.
    pub fn camera(&self) -> u32 {
        self.camera
    }

    /// Whether the host shows the panel: a hidden one is not drawn.
    pub fn panel_shown(&self) -> bool {
        self.panel_shown
    }

    /// [`Guest::present_on`] the panel.
    pub fn present(&mut self, index: usize, submission: wgpu::SubmissionIndex) -> Result<()> {
        self.present_on(Surface::Panel, index, submission)
    }

    /// When some surface's textures are due to be swapped for ones of exactly its size, if they are
    /// larger than it: [`TRIM_AFTER`] after its last resize.
    pub fn trim_due(&self) -> Option<Instant> {
        std::iter::once(&self.panel).chain(&self.parts).filter_map(Pool::trim_due).min()
    }

    /// Swap larger textures for ones of exactly the surface's size once it has held its size for
    /// [`TRIM_AFTER`]: the multisampled and depth targets, the clear and the resolve then cover
    /// only what the host shows. Returns whether any were swapped, and so whether a frame must be
    /// drawn into the new textures.
    pub fn trim_textures(&mut self) -> Result<bool> {
        let now = Instant::now();
        let due: Vec<Surface> = std::iter::once(&self.panel)
            .chain(&self.parts)
            .filter(|pool| pool.trim_due().is_some_and(|at| now >= at))
            .map(|pool| pool.surface)
            .collect();
        for surface in &due {
            if let Some(pool) = self.pool_mut(*surface) {
                pool.resized_at = None;
            }
            self.new_pool(*surface, true)?;
        }
        Ok(!due.is_empty())
    }

    /// How long the last frame announced to the host took on the GPU, from its submission.
    pub fn last_gpu_time(&self) -> Duration {
        Duration::from_micros(self.gpu_time_us.load(Ordering::Relaxed))
    }

    /// Tell the host the user changed tool sets from inside the guest.
    pub fn tool_sets_changed(&mut self, enabled: Vec<String>) -> Result<()> {
        self.peer.note(&GuestNote::ToolSetsChanged(ToolSets { enabled }), Vec::new()).map(|_| ())
    }

    /// Answer the host's [`GuestEvent::Save`] request `req`: how the save ended, or why it failed.
    pub fn saved(&mut self, req: u64, outcome: std::result::Result<SaveOutcome, Failure>) -> Result<()> {
        let outcome = match outcome {
            Ok(saved) => Ok(serde_json::to_value(saved).map_err(|e| Error(e.to_string()))?),
            Err(failure) => Err(failure),
        };
        self.answer(req, outcome)
    }

    /// Answer the host's [`GuestEvent::Run`] request `req` with the command's reply, or its failure.
    pub fn ran(&mut self, req: u64, result: std::result::Result<Value, Failure>) -> Result<()> {
        self.answer(req, result)
    }

    /// Answer the host's design request `req`: `Ok` when the design was opened, or why it could not
    /// be.
    pub fn design_answer(&mut self, req: u64, result: std::result::Result<(), Failure>) -> Result<()> {
        self.answer(req, result.map(|()| serde_json::json!({})))
    }

    /// Tell the host whether the app took its look, request `req`, or why not.
    pub fn look_taken(&mut self, req: u64, result: std::result::Result<(), Failure>) -> Result<()> {
        self.answer(req, result.map(|()| serde_json::json!({})))
    }

    /// The app's catalogue as it is now: the host is told when it changed (`commands.changed`).
    pub fn publish_catalogue(&mut self, commands: Vec<CommandSpec>) -> Result<()> {
        if let Some(changed) = self.commands.publish(commands) {
            self.peer.note(&changed, Vec::new())?;
        }
        Ok(())
    }

    /// How far the host's open request `progress.req` is (a run of a command, a tool call): the
    /// newest is sent at the session's pace ([`Guest::flush_progress`]).
    pub fn progress(&mut self, progress: Progress) {
        if self.peer.awaits(progress.req) {
            self.progress.insert(progress.req, progress);
        }
    }

    /// Send the progress that is due; what is not stays for a later call.
    pub fn flush_progress(&mut self) -> Result<()> {
        let held: Vec<Progress> = self.progress.values().cloned().collect();
        for progress in held {
            if self.peer.progress(&progress)? || !self.peer.awaits(progress.req) {
                self.progress.remove(&progress.req);
            }
        }
        Ok(())
    }

    /// Answer look request `req`, which a newer look replaced before the app took it.
    pub fn look_replaced(&mut self, req: u64) -> Result<()> {
        self.answer(req, Err(Failure::refused(codes::LOOK_REPLACED, "a newer look replaced it before it was taken")))
    }

    /// Answer request `req` as cancelled: the host withdrew it before the app took it.
    pub fn cancelled(&mut self, req: u64) -> Result<()> {
        self.answer(req, Err(Failure::cancelled()))
    }

    /// The user changed the view in the app's viewport (feature `view`). It answers the last host
    /// view taken, so a host that sent a newer one since drops it.
    pub fn view_changed(&mut self, view: crate::protocol::ViewState) -> Result<()> {
        self.peer.note(&GuestNote::ViewChanged(ViewSet { serial: self.view, view }), Vec::new()).map(|_| ())
    }

    /// The user asks for the guest to be `docked` in the host, or to have a window of its own
    /// (feature `undock`); the host decides.
    pub fn undock_wanted(&mut self, docked: bool) -> Result<()> {
        self.peer.note(&undock::GuestNote::Wanted(undock::Wanted { docked }), Vec::new()).map(|_| ())
    }

    /// The user closed the guest's own window (feature `undock`): it goes back into the host, which
    /// sends `undock.in`.
    pub fn undock_closed(&mut self) -> Result<()> {
        self.peer.note(&undock::GuestNote::Closed(Empty {}), Vec::new()).map(|_| ())
    }

    /// Answer the host's [`GuestEvent::UndockOut`] or [`GuestEvent::UndockIn`] request `req`: `Ok`
    /// once the move is done, or why the guest could not move.
    pub fn undock_answer(&mut self, req: u64, result: std::result::Result<(), Failure>) -> Result<()> {
        self.answer(req, result.map(|()| serde_json::json!({})))
    }

    /// Tell the host whether the app has work its file does not hold (feature `document`).
    pub fn modified(&mut self, modified: bool) -> Result<()> {
        self.peer.note(&GuestNote::Modified(Modified { modified }), Vec::new()).map(|_| ())
    }

    /// The user copied `text`: it goes to the host's clipboard (feature `clipboard`).
    pub fn copied(&mut self, text: String) -> Result<()> {
        self.peer.note(&GuestNote::Copied(Clipboard { text }), Vec::new()).map(|_| ())
    }

    /// Ask the host for one [`GuestEvent::FrameNext`].
    pub fn request_frame(&mut self) -> Result<()> {
        self.peer.note(&GuestNote::FrameRequest(Empty {}), Vec::new()).map(|_| ())
    }

    /// The app has kept its work after the host's `session.close`: answer it, as the last thing
    /// before exiting.
    pub fn closed(&mut self) {
        if let Some(req) = self.close_request.take()
            && let Err(e) = self.peer.answer(req, Ok(serde_json::json!({})))
        {
            log::info!("the host stopped listening before the close was answered: {e}");
        }
    }

    /// The guest closes by itself: the user closed it from inside, or it stops on an error.
    pub fn goodbye(&mut self, reason: Reason) {
        self.peer.goodbye(reason);
    }
}

/// What the GPU waiter sends, in order.
enum Queued {
    /// A frame on its way through the GPU: `ready` once `submission` is done.
    Frame { submission: wgpu::SubmissionIndex, at: Instant, ready: GuestNote },
    /// A note that must follow the frames queued before it (a texture's removal).
    Note(GuestNote),
}

/// The thread that waits for each presented frame's GPU work and then sends its `frame.ready`, in
/// the order the frames were presented (the queue finishes them in that order), and sends each note
/// queued after them once they are sent. It ends when the guest goes away.
fn spawn_gpu_waiter(device: wgpu::Device, mut notes: NoteSender<Shared>, gpu_time_us: Arc<AtomicU64>) -> Result<mpsc::Sender<Queued>> {
    let (queue, arrived) = mpsc::channel::<Queued>();
    std::thread::Builder::new()
        .name("craft-dock GPU waiter".into())
        .spawn(move || {
            for queued in arrived {
                let note = match queued {
                    Queued::Frame { submission, at, ready } => {
                        let wait = wgpu::PollType::Wait { submission_index: Some(submission), timeout: None };
                        if let Err(e) = device.poll(wait) {
                            log::warn!("waiting for the GPU failed: {e}");
                        }
                        let micros = u64::try_from(at.elapsed().as_micros()).unwrap_or(u64::MAX);
                        gpu_time_us.store(micros, Ordering::Relaxed);
                        ready
                    }
                    Queued::Note(note) => note,
                };
                if let Err(e) = notes.note(&note) {
                    log::info!("the host stopped listening for frames: {e}");
                    break;
                }
            }
        })
        .map_err(|e| Error(format!("could not start the GPU waiter thread: {e}")))?;
    Ok(queue)
}

/// The texture size for a panel side of `pixels`: the next step of [`POOL_STEP`] at or above it
/// with a quarter to spare, so a growing panel gets new textures every so often, not every frame.
/// A panel that shrinks below a pool's size keeps the pool while this rule would give the same
/// or a larger size, so only a large shrink replaces it.
fn pool_size_for(pixels: u32) -> u32 {
    let wanted = pixels.max(1).saturating_add(pixels / 4);
    wanted.div_ceil(POOL_STEP).saturating_mul(POOL_STEP)
}

/// How long the panel must hold its size before larger textures are swapped for exact ones.
const TRIM_AFTER: Duration = Duration::from_millis(300);

/// Texture sides are multiples of this many pixels.
const POOL_STEP: u32 = 256;

/// Open a device on the adapter the host named. Sharing only works within one GPU and backend.
fn open_device(
    wanted: &AdapterId,
    describe: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
) -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    let seen: Vec<String> = adapters.iter().map(|a| format!("{:?}", AdapterId::of(a))).collect();
    let Some(adapter) = adapters.into_iter().find(|a| AdapterId::of(a) == *wanted) else {
        return Err(Error(format!("the host renders on {wanted:?}, which this process cannot see (it sees {seen:?})")));
    };
    let descriptor = describe(&adapter);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&descriptor)).map_err(|e| Error(format!("could not open the GPU device: {e}")))?;
    Ok((instance, adapter, device, queue))
}

/// `mcp.tools` and `mcp.call` to a guest that agreed `mcp` and gave no tools.
fn no_tools() -> Failure {
    Failure::new(Class::Unavailable, codes::MCP_NO_TOOLS, "this app serves no tools")
}
