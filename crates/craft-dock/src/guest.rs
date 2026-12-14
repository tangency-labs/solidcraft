//! The guest role: an app running inside another app's panel.
//!
//! A guest has no window. It says `session.hello`, opens a wgpu device on the host's GPU, creates a
//! small pool of shared textures for each of its surfaces (the panel, and each part the host placed
//! on its own), adds each to the host, and for each frame draws into a free one and tells the host
//! it is ready.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::envelope::{Cancel, Envelope, Failure, Outgoing, Response};
use crate::input::Translator;
use crate::protocol::{
    AdapterId, DOCUMENT, Decode, DesignChange, DesignOpen, FRAMES, Format, FrameNext, FrameReady, GuestNote, GuestRequest, HostNote, HostRequest,
    LookSet, Modified, POPUPS, Part, PartPlaced, PartRemoved, PopupsShown, Resize, Role, Run, SURFACES, SaveOutcome, Shown, Size, Surface, TOOL_SETS,
    TextureAdded, TextureId, ToolSet, ToolSets, VIEW, ViewSet,
};
use crate::session::{self, AppInfo, CORE, Empty, Features, Goodbye, Hello, Reason, SessionError, Welcome};
use crate::surface::{self, POOL_SIZE, SharedTexture};
use crate::transport::desktop::{self, Fd, Sender};
use crate::transport::{MessageReceiver, MessageSender, Received};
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
    DrawNext,
    /// The host asked us to close (answer with [`Guest::closed`] once the work is kept), or it is
    /// gone. Either way: save recovery state and exit.
    Close,
    /// The user saved in the host: save too, and answer with [`Guest::saved`] (feature `document`).
    Save {
        serial: u64,
    },
    /// The host now shows part `role` on its own, or changed its size; its textures are ready
    /// (feature `surfaces`).
    PartPlaced(Role),
    /// The host no longer shows part `role` on its own: draw it inside the panel again.
    PartRemoved(Role),
    /// Run command `command` with `params` and answer with [`Guest::ran`] (feature `commands`).
    Run {
        serial: u64,
        command: String,
        params: Value,
    },
    /// The host named its design as the geometry, or closed it; answer an opened or changed one with
    /// [`Guest::design_answer`] (feature `design`).
    Design(crate::design::DesignRequest),
    /// The host's camera moved (feature `layer3d`); it grants a frame, as `DrawNext` does.
    Camera(crate::protocol::Camera),
    /// The host shows the panel, or hides it: a hidden panel is not drawn.
    Shown(bool),
    /// The host's view (feature `view`): the app's viewport shows it.
    View(crate::protocol::ViewState),
    /// The host's look, request `serial`: the app takes it as its own (feature `look`).
    Look {
        serial: u64,
        look: crate::protocol::Look,
    },
    /// The host no longer wants the answer to request `serial`: one not handed to the app yet is
    /// answered [`Guest::cancelled`].
    Cancel(u64),
}

/// What device to ask the GPU for, given the adapter: the same function eframe's
/// `WgpuSetupCreateNew::device_descriptor` holds, so an app passes its window's own.
pub type DeviceDescriptor = std::sync::Arc<dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> + Send + Sync>;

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

pub struct Guest {
    /// Shared with the GPU waiter thread, which sends `frame.ready` once a frame's GPU work is done.
    /// Each message is written whole under the lock.
    tx: Arc<Mutex<Sender>>,
    /// Frames submitted to the GPU, for the waiter thread to announce when they are done.
    gpu_waiter: mpsc::Sender<Submitted>,
    /// How long the last announced frame took on the GPU, from its submission (microseconds).
    gpu_time_us: Arc<AtomicU64>,
    rx: mpsc::Receiver<Received<Envelope, Fd>>,
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The features both sides speak.
    agreed: Features,
    /// The panel's textures and size: the guest's whole interface, less the placed parts.
    panel: Pool,
    /// The parts the host placed on their own, each with its own textures and size.
    parts: Vec<Pool>,
    /// The last texture id given.
    last_texture: u32,
    pub dark_mode: bool,
    /// The serial of the host's newest camera (feature `layer3d`).
    camera: u32,
    /// The serial of the last host view taken (feature `view`).
    view: u32,
    /// Whether the host shows the panel.
    panel_shown: bool,
    /// The host's requests not answered yet.
    open: HashSet<u64>,
    /// The `session.close` request, once the host sent it.
    close_request: Option<u64>,
    /// The guest's own requests (none but `session.hello` yet).
    outgoing: Outgoing<()>,
    /// The host's input as egui events.
    translator: Translator,
    /// Whether the guest has the keyboard, and the surface keys go to: the one last pressed.
    focus: FocusAndKeys,
    closed: bool,
    /// The host's end of the channel closed (it exited or crashed), as opposed to a `session.close`.
    host_gone: bool,
}

impl Guest {
    /// Connect to the host that started this process and complete the handshake.
    pub fn connect(app: &AppInfo, tool_sets: Vec<ToolSet>) -> Result<Guest> {
        Self::connect_with_device(app, tool_sets, &|_| wgpu::DeviceDescriptor { label: Some("craft-dock guest"), ..Default::default() })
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
    /// beyond what every guest does (`core`, `frames`, `tool_sets`), such as
    /// [`crate::protocol::DOCUMENT`], and which `parts` of its interface it can draw on their own
    /// (feature `surfaces`).
    pub fn connect_with(
        app: &AppInfo,
        tool_sets: Vec<ToolSet>,
        features: &[(&str, u32)],
        parts: Vec<Part>,
        device: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
    ) -> Result<Guest> {
        let (mut tx, receiver) = desktop::connect_to_host()?;
        let (forward, rx) = mpsc::channel();
        receiver.listen(move |received: Received<Envelope, Fd>| {
            if let Received::Closed(reason) | Received::Malformed(reason) = &received {
                log::info!("host channel closed: {reason}");
            }
            let _ = forward.send(received);
        })?;

        let features: Features = [CORE, FRAMES, TOOL_SETS].iter().chain(features).map(|(name, version)| ((*name).to_owned(), *version)).collect();
        let parts = session::speaks(&features, SURFACES).then_some(parts);
        let hello = Hello { protocol: session::PROTOCOL, app: app.clone(), features, tool_sets: Some(tool_sets), parts };
        let mut outgoing = Outgoing::default();
        let request = outgoing.request((), session::HELLO, GuestRequest::Hello(hello).params()?, None);
        let hello_req = request.req;
        tx.send(&Envelope::Request(request), Vec::new())?;
        // The host sends nothing before its answer.
        let welcome = match rx.recv() {
            Ok(Received::Message(Envelope::Response(Response { res, outcome }), _)) if res == hello_req => outcome,
            Ok(Received::Message(other, _)) => return Err(Error(format!("the host sent {other:?} before it answered session.hello"))),
            Ok(Received::Malformed(reason) | Received::Closed(reason)) => return Err(Error(format!("the host is gone: {reason}"))),
            Err(_) => return Err(Error("the channel's reader stopped".into())),
        };
        outgoing.answered(hello_req);
        let welcome = welcome.map_err(|failure| Error(format!("the host refused this guest: {failure}")))?;
        let Welcome { features: agreed, display, .. } =
            serde_json::from_value(welcome).map_err(|e| Error(format!("the host's answer to session.hello: {e}")))?;
        let wanted = display.adapter.ok_or_else(|| Error("the host named no GPU to draw on".into()))?;

        let (instance, adapter, device, queue) = open_device(&wanted, device)?;

        let tx = Arc::new(Mutex::new(tx));
        let gpu_time_us = Arc::new(AtomicU64::new(0));
        let gpu_waiter = spawn_gpu_waiter(device.clone(), tx.clone(), gpu_time_us.clone())?;

        let mut guest = Guest {
            tx,
            gpu_waiter,
            gpu_time_us,
            rx,
            instance,
            adapter,
            device,
            queue,
            agreed,
            panel: Pool::new(Surface::Panel, display.size.width, display.size.height, display.scale),
            parts: Vec::new(),
            last_texture: 0,
            dark_mode: display.dark,
            camera: 0,
            view: 0,
            panel_shown: display.shown,
            open: HashSet::new(),
            close_request: None,
            outgoing,
            translator: Translator::default(),
            focus: FocusAndKeys::default(),
            closed: false,
            host_gone: false,
        };
        guest.new_pool(Surface::Panel, false)?;
        Ok(guest)
    }

    /// Whether the session agreed `feature` at its version or a later one.
    pub fn speaks(&self, feature: (&str, u32)) -> bool {
        session::speaks(&self.agreed, feature)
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
    /// pool's textures are removed; one the host still shows stays valid on its side, which holds
    /// its own reference to that memory.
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
            self.send_with(GuestNote::TextureAdded(added), fds.next().into_iter().collect())?;
            ids.push(id);
        }
        let Some(pool) = self.pool_mut(surface) else { return Err(Error(format!("no surface {surface:?}"))) };
        let old = std::mem::replace(&mut pool.ids, ids);
        pool.texture_width = width;
        pool.texture_height = height;
        pool.textures = std::mem::take(&mut exported.textures);
        pool.busy = vec![false; pool.textures.len()];
        pool._keep = Some(exported);
        for id in old {
            self.send(GuestNote::TextureRemoved(TextureId { id }))?;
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
            Ok(received) => Some(received),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Received::Closed("the channel's reader stopped".into())),
        };
        while let Some(received) = next {
            match received {
                Received::Message(envelope, _) => self.receive(&mut events, envelope),
                Received::Malformed(reason) => self.protocol_error(&mut events, &reason),
                Received::Closed(_) => {
                    self.host_gone = true;
                    self.close(&mut events);
                }
            }
            if self.closed {
                break;
            }
            next = self.rx.try_recv().ok();
        }
        events
    }

    fn receive(&mut self, events: &mut Vec<GuestEvent>, envelope: Envelope) {
        match envelope {
            Envelope::Request(request) => {
                let req = request.req;
                match HostRequest::decode(&request.method, request.params) {
                    Ok(asked) if !self.speaks((asked.feature(), 1)) => {
                        self.answer_now(events, req, Err(Failure::not_agreed(asked.method(), asked.feature())));
                    }
                    Ok(asked) => self.take_request(events, req, asked),
                    Err(Decode::Unknown) => self.answer_now(events, req, Err(Failure::unknown_method(&request.method))),
                    Err(Decode::BadParams(e)) => self.answer_now(events, req, Err(Failure::bad_params(&request.method, e))),
                }
            }
            Envelope::Response(Response { res, .. }) => {
                if self.outgoing.answered(res).is_none() {
                    self.protocol_error(events, &format!("the host answered request {res}, which is not open"));
                }
            }
            Envelope::Note(note) => match HostNote::decode(&note.note, note.params) {
                Ok(note) if !self.speaks((note.feature(), 1)) => {
                    let message = format!("the host sent {} of feature `{}`, which was not agreed", note.name(), note.feature());
                    self.protocol_error(events, &message);
                }
                Ok(note) => self.take_note(events, note),
                Err(Decode::Unknown) => self.protocol_error(events, &format!("the host sent note `{}`, which this guest does not know", note.note)),
                Err(Decode::BadParams(e)) => self.protocol_error(events, &format!("the host's {}: {e}", note.note)),
            },
        }
    }

    fn take_request(&mut self, events: &mut Vec<GuestEvent>, req: u64, asked: HostRequest) {
        let serial = req;
        match asked {
            HostRequest::Ping(Empty {}) => return self.answer_now(events, req, Ok(serde_json::json!({}))),
            HostRequest::Close(Empty {}) => {
                self.close_request = Some(req);
                return self.close(events);
            }
            HostRequest::Save(Empty {}) => events.push(GuestEvent::Save { serial }),
            HostRequest::DesignOpen(DesignOpen { path, name, bodies }) => {
                events.push(GuestEvent::Design(crate::design::DesignRequest::Opened { serial, path, name, bodies }));
            }
            HostRequest::DesignChange(DesignChange { path, bodies }) => {
                events.push(GuestEvent::Design(crate::design::DesignRequest::Changed { serial, path, bodies }));
            }
            HostRequest::Run(Run { name, params }) => events.push(GuestEvent::Run { serial, command: name, params }),
            HostRequest::LookSet(LookSet { look }) => events.push(GuestEvent::Look { serial, look }),
        }
        self.open.insert(req);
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
                let (removed, kept): (Vec<Pool>, Vec<Pool>) = std::mem::take(&mut self.parts)
                    .into_iter()
                    .partition(|pool| matches!(pool.surface, Surface::Part(r) | Surface::Popups(r) if r == role));
                self.parts = kept;
                for id in removed.iter().flat_map(|pool| pool.ids.iter().copied()) {
                    if let Err(e) = self.send(GuestNote::TextureRemoved(TextureId { id })) {
                        log::info!("could not remove texture {id}: {e}");
                    }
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
                let pressed = matches!(input.event, crate::protocol::PointerEvent::Button { pressed: true, .. });
                if pressed {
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
            HostNote::Focus(focus) => {
                self.focus.focused = focus.focused;
                events.push(GuestEvent::Input { events: Vec::new(), focused: focus.focused, surface: self.focus.keys_to });
            }
            HostNote::ToolSetsSet(ToolSets { enabled }) => events.push(GuestEvent::ToolSets(enabled)),
            HostNote::FrameNext(FrameNext { .. }) => events.push(GuestEvent::DrawNext),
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
            HostNote::Cancel(Cancel { req }) => {
                if self.open.contains(&req) {
                    events.push(GuestEvent::Cancel(req));
                }
            }
            // Progress on the guest's own requests: it waits for nothing that long.
            HostNote::Progress(progress) => log::debug!("the host's progress on request {}: {}", progress.req, progress.done),
            HostNote::Error(SessionError { message }) => {
                log::warn!("the host ended the session: {message}");
                self.host_gone = true;
                self.close(events);
            }
        }
    }

    fn close(&mut self, events: &mut Vec<GuestEvent>) {
        self.closed = true;
        events.push(GuestEvent::Close);
    }

    /// The guest could not go on (its textures failed): close, telling the host why when it goes.
    fn crash(&mut self, events: &mut Vec<GuestEvent>) {
        self.goodbye(Reason::Crashed);
        self.host_gone = true;
        self.close(events);
    }

    /// The host broke the protocol: say what was wrong, and close.
    fn protocol_error(&mut self, events: &mut Vec<GuestEvent>, reason: &str) {
        log::error!("the host broke the protocol: {reason}");
        let _ = self.send(GuestNote::Error(SessionError { message: reason.to_owned() }));
        self.host_gone = true;
        self.close(events);
    }

    /// Answer a request the runner never hands to the app.
    fn answer_now(&mut self, events: &mut Vec<GuestEvent>, req: u64, outcome: std::result::Result<Value, Failure>) {
        if let Err(e) = self.send_envelope(&Envelope::response(req, outcome), Vec::new()) {
            log::info!("the host stopped listening: {e}");
            self.host_gone = true;
            self.close(events);
        }
    }

    /// Answer the host's open request `req`; one answered already (cancelled) is not answered again.
    fn answer(&mut self, req: u64, outcome: std::result::Result<Value, Failure>) -> Result<()> {
        if !self.open.remove(&req) {
            log::warn!("request {req} is not open: its answer is dropped");
            return Ok(());
        }
        self.send_envelope(&Envelope::response(req, outcome), Vec::new())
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
            self.send(GuestNote::PopupsShown(PopupsShown { role, rect }))?;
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
        let frame = Submitted { submission, at: Instant::now(), ready: GuestNote::FrameReady(ready).envelope()? };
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

    /// Send `note` when its feature was agreed; a note of a feature the two did not agree is never
    /// sent.
    fn send(&self, note: GuestNote) -> Result<()> {
        self.send_with(note, Vec::new())
    }

    fn send_with(&self, note: GuestNote, fds: Vec<Fd>) -> Result<()> {
        if !self.speaks((note.feature(), 1)) {
            return Ok(());
        }
        self.send_envelope(&note.envelope()?, fds)
    }

    fn send_envelope(&self, envelope: &Envelope, fds: Vec<Fd>) -> Result<()> {
        let mut tx = self.tx.lock().map_err(|_| Error("the channel's lock was poisoned".into()))?;
        tx.send(envelope, fds)?;
        Ok(())
    }

    /// Tell the host the user changed tool sets from inside the guest.
    pub fn tool_sets_changed(&mut self, enabled: Vec<String>) -> Result<()> {
        self.send(GuestNote::ToolSetsChanged(ToolSets { enabled }))
    }

    /// Answer the host's [`GuestEvent::Save`] request `serial`: how the save ended, or why it
    /// failed (`document.write_failed`).
    pub fn saved(&mut self, serial: u64, outcome: std::result::Result<SaveOutcome, String>) -> Result<()> {
        let outcome = match outcome {
            Ok(saved) => Ok(serde_json::to_value(saved).map_err(|e| Error(e.to_string()))?),
            Err(reason) => Err(Failure::refused(WRITE_FAILED, reason)),
        };
        self.answer(serial, outcome)
    }

    /// Answer the host's [`GuestEvent::Run`] request `serial` with the command's reply, or its
    /// error (`commands.failed`).
    pub fn ran(&mut self, serial: u64, result: std::result::Result<Value, String>) -> Result<()> {
        self.answer(serial, result.map_err(|reason| Failure::refused(COMMAND_FAILED, reason)))
    }

    /// Answer the host's design request `serial`: `Ok` when the design was opened, or why it could
    /// not be (`design.unreadable`).
    pub fn design_answer(&mut self, serial: u64, result: std::result::Result<(), String>) -> Result<()> {
        self.answer(serial, result.map(|()| serde_json::json!({})).map_err(|reason| Failure::refused(DESIGN_UNREADABLE, reason)))
    }

    /// Tell the host whether the app took its look, request `serial`, or why not (`look.refused`).
    pub fn look_taken(&mut self, serial: u64, result: std::result::Result<(), String>) -> Result<()> {
        self.answer(serial, result.map(|()| serde_json::json!({})).map_err(|reason| Failure::refused(LOOK_REFUSED, reason)))
    }

    /// Answer request `serial` as cancelled: the host withdrew it, or a newer one replaced it,
    /// before the app took it.
    pub fn cancelled(&mut self, serial: u64) -> Result<()> {
        self.answer(serial, Err(Failure::cancelled()))
    }

    /// The user changed the view in the app's viewport (feature `view`). It answers the last host
    /// view taken, so a host that sent a newer one since drops it.
    pub fn view_changed(&mut self, view: crate::protocol::ViewState) -> Result<()> {
        if !self.speaks(VIEW) {
            return Ok(());
        }
        self.send(GuestNote::ViewChanged(ViewSet { serial: self.view, view }))
    }

    /// Tell the host whether the app has work its file does not hold (feature `document`).
    pub fn modified(&mut self, modified: bool) -> Result<()> {
        if !self.speaks(DOCUMENT) {
            return Ok(());
        }
        self.send(GuestNote::Modified(Modified { modified }))
    }

    /// Ask the host for one [`GuestEvent::DrawNext`].
    pub fn request_frame(&mut self) -> Result<()> {
        self.send(GuestNote::FrameRequest(Empty {}))
    }

    /// The app has kept its work after the host's `session.close`: answer it, as the last thing
    /// before exiting.
    pub fn closed(&mut self) {
        if let Some(req) = self.close_request.take()
            && let Err(e) = self.send_envelope(&Envelope::response(req, Ok(serde_json::json!({}))), Vec::new())
        {
            log::info!("the host stopped listening before the close was answered: {e}");
        }
    }

    /// The guest closes by itself: the user closed it from inside, or it stops on an error.
    pub fn goodbye(&mut self, reason: Reason) {
        if !self.host_gone {
            let _ = self.send(GuestNote::Goodbye(Goodbye { reason }));
        }
    }
}

/// Failure codes of the guest's answers.
const WRITE_FAILED: &str = "document.write_failed";
const DESIGN_UNREADABLE: &str = "design.unreadable";
const COMMAND_FAILED: &str = "commands.failed";
const LOOK_REFUSED: &str = "look.refused";

/// A frame on its way through the GPU: what to tell the host once `submission` is done.
struct Submitted {
    submission: wgpu::SubmissionIndex,
    at: Instant,
    ready: Envelope,
}

/// The thread that waits for each presented frame's GPU work and then sends its `frame.ready`, in
/// the order the frames were presented (the queue finishes them in that order). It ends when the
/// guest goes away.
fn spawn_gpu_waiter(device: wgpu::Device, tx: Arc<Mutex<Sender>>, gpu_time_us: Arc<AtomicU64>) -> Result<mpsc::Sender<Submitted>> {
    let (frames, arrived) = mpsc::channel::<Submitted>();
    std::thread::Builder::new()
        .name("craft-dock GPU waiter".into())
        .spawn(move || {
            for frame in arrived {
                let wait = wgpu::PollType::Wait { submission_index: Some(frame.submission), timeout: None };
                if let Err(e) = device.poll(wait) {
                    log::warn!("waiting for the GPU failed: {e}");
                }
                let micros = u64::try_from(frame.at.elapsed().as_micros()).unwrap_or(u64::MAX);
                gpu_time_us.store(micros, Ordering::Relaxed);
                let Ok(mut tx) = tx.lock() else { break };
                if let Err(e) = tx.send(&frame.ready, Vec::new()) {
                    log::info!("the host stopped listening for frames: {e}");
                    break;
                }
            }
        })
        .map_err(|e| Error(format!("could not start the GPU waiter thread: {e}")))?;
    Ok(frames)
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
