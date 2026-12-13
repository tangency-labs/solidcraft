//! The guest role: an app running inside another app's panel.
//!
//! A guest has no window. It opens a wgpu device on the host's GPU, creates a small pool of
//! shared textures for each of its surfaces (the panel, and each part the host placed on its own),
//! and for each frame draws into a free one and tells the host it is ready.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::channel::{self, Sender};
use crate::protocol::{AdapterId, GuestToHost, HostToGuest, PROTOCOL_VERSION, Part, Role, SaveOutcome, Surface, ToolSet};
use crate::surface::{self, POOL_SIZE, SharedTexture};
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
    /// The host asked us to close, or it is gone. Either way: save recovery state and exit.
    Close,
    /// The user saved in the host: save too, and answer with [`Guest::saved`] (feature `document`).
    Save {
        serial: u32,
    },
    /// The host now shows part `role` on its own, or changed its size; its textures are ready
    /// (feature `surfaces`).
    PartPlaced(Role),
    /// The host no longer shows part `role` on its own: draw it inside the panel again.
    PartRemoved(Role),
    /// Run command `command` with `params` and answer with [`Guest::ran`] (feature `commands`).
    Run {
        serial: u32,
        command: String,
        params: serde_json::Value,
    },
    /// The host named its design as the geometry, or closed it; answer with [`Guest::design_answer`]
    /// (feature `design`).
    Design(crate::design::DesignRequest),
    /// The host's camera moved (feature `layer3d`); it grants a frame, as `DrawNext` does.
    Camera(crate::protocol::Camera),
    /// The host shows the panel, or hides it: a hidden panel is not drawn.
    Shown(bool),
    /// The host's view (feature `view`): the app's viewport shows it.
    View(crate::protocol::ViewState),
    /// The host's look, number `serial`: the app takes it as its own (feature `look`).
    Look {
        serial: u32,
        look: crate::protocol::Look,
    },
}

/// What device to ask the GPU for, given the adapter: the same function eframe's
/// `WgpuSetupCreateNew::device_descriptor` holds, so an app passes its window's own.
pub type DeviceDescriptor = std::sync::Arc<dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> + Send + Sync>;

/// One surface's shared textures and the size the host shows it at.
struct Pool {
    surface: Surface,
    textures: Vec<SharedTexture>,
    /// Keeps platform share handles open for as long as the textures are in use.
    _keep: Option<surface::ExportedPool>,
    /// A texture is busy from `present` until the host releases it.
    busy: Vec<bool>,
    generation: u32,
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
    /// A placed part's room, where its popups may go (`PartPlaced`); on a part's popups, where
    /// they are now. In the part's points.
    room: Option<[f32; 4]>,
}

impl Pool {
    fn new(surface: Surface, width: u32, height: u32, pixels_per_point: f32) -> Self {
        Self {
            surface,
            textures: Vec::new(),
            _keep: None,
            busy: Vec::new(),
            generation: 0,
            texture_width: 0,
            texture_height: 0,
            resized_at: Some(Instant::now()),
            width: width.max(1),
            height: height.max(1),
            pixels_per_point,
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

pub struct Guest {
    /// Shared with the GPU waiter thread, which sends `FrameReady` once a frame's GPU work is done.
    /// Each message is written whole under the lock.
    tx: Arc<Mutex<Sender>>,
    /// Frames submitted to the GPU, for the waiter thread to announce when they are done.
    gpu_waiter: mpsc::Sender<Submitted>,
    /// How long the last announced frame took on the GPU, from its submission (microseconds).
    gpu_time_us: Arc<AtomicU64>,
    rx: mpsc::Receiver<Option<HostToGuest>>,
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The panel's textures and size: the guest's whole interface, less the placed parts.
    panel: Pool,
    /// The parts the host placed on their own, each with its own textures and size.
    parts: Vec<Pool>,
    pub dark_mode: bool,
    /// The serial of the host's newest camera (feature `layer3d`).
    camera: u32,
    /// The serial of the last host view taken (feature `view`).
    view: u32,
    /// Whether the host shows the panel.
    panel_shown: bool,
    /// The tool sets the host asked for in `Welcome` (empty: use the embedded default).
    pub requested_tool_sets: Vec<String>,
    closed: bool,
    /// The host's end of the channel closed (it exited or crashed), as opposed to a `Close` it sent.
    host_gone: bool,
}

impl Guest {
    /// Connect to the host that started this process and complete the handshake.
    pub fn connect(app: &str, tool_sets: Vec<ToolSet>) -> Result<Guest> {
        Self::connect_with_device(app, tool_sets, &|_| wgpu::DeviceDescriptor { label: Some("craft-embed guest"), ..Default::default() })
    }

    /// [`Guest::connect`], opening the device `device` describes: an app whose drawing needs GPU
    /// features or limits beyond the defaults passes its window's own description.
    pub fn connect_with_device(
        app: &str,
        tool_sets: Vec<ToolSet>,
        device: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
    ) -> Result<Guest> {
        Self::connect_with(app, tool_sets, &[], Vec::new(), device)
    }

    /// [`Guest::connect_with_device`], saying in `Hello` which `features` beyond the core messages
    /// the app speaks (such as [`crate::protocol::DOCUMENT`]), so the host may send their messages,
    /// and which `parts` of its interface it can draw on their own (feature `surfaces`).
    pub fn connect_with(
        app: &str,
        tool_sets: Vec<ToolSet>,
        features: &[(&str, u32)],
        parts: Vec<Part>,
        device: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
    ) -> Result<Guest> {
        let (mut tx, mut receiver) = channel::connect_to_host()?;
        let features = features.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
        tx.send(&GuestToHost::Hello { protocol: PROTOCOL_VERSION, app: app.to_owned(), tool_sets, features, parts })?;

        let (welcome, _) = receiver.recv_with_fds::<HostToGuest>()?;
        let HostToGuest::Welcome { protocol, adapter: wanted, width, height, pixels_per_point, dark_mode, tool_sets } = welcome else {
            return Err(Error("the host did not answer Hello with Welcome".into()));
        };
        if protocol != PROTOCOL_VERSION {
            return Err(Error(format!("the host speaks protocol {protocol}, this guest {PROTOCOL_VERSION}")));
        }

        let (instance, adapter, device, queue) = open_device(&wanted, device)?;

        // From here on a thread owns the receiving half, so the main loop can wait with a timeout.
        let (forward, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("craft-embed guest reader".into())
            .spawn(move || {
                loop {
                    match receiver.recv_with_fds::<HostToGuest>() {
                        Ok((message, _)) => {
                            if forward.send(Some(message)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            log::info!("host channel closed: {e}");
                            let _ = forward.send(None);
                            break;
                        }
                    }
                }
            })
            .map_err(|e| Error(format!("could not start the reader thread: {e}")))?;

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
            panel: Pool::new(Surface::Panel, width, height, pixels_per_point),
            parts: Vec::new(),
            dark_mode,
            camera: 0,
            view: 0,
            panel_shown: true,
            requested_tool_sets: tool_sets,
            closed: false,
            host_gone: false,
        };
        guest.new_pool(Surface::Panel, false)?;
        Ok(guest)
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

    /// Create a pool for `surface`'s current size and announce it: with room to grow while the
    /// surface is being resized, or `exact`ly its size once it has settled. Any frame of the old
    /// pool the host still shows stays valid on its side: it holds its own reference to that
    /// memory.
    fn new_pool(&mut self, surface: Surface, exact: bool) -> Result<()> {
        let max = self.device.limits().max_texture_dimension_2d;
        let Some(pool) = self.pool(surface) else { return Err(Error(format!("no surface {surface:?}"))) };
        let (width, height) =
            if exact { (pool.width, pool.height) } else { (pool_size_for(pool.width).min(max), pool_size_for(pool.height).min(max)) };
        let mut exported = surface::export_pool(&self.device, width, height, POOL_SIZE)?;
        let generation = pool.generation + 1;
        let message = GuestToHost::SurfaceSet { surface, generation, width, height, textures: exported.handles.clone() };
        let fds = std::mem::take(&mut exported.fds);
        self.send_with_fds(&message, &fds)?;
        drop(fds); // The host has its own copies now.
        let Some(pool) = self.pool_mut(surface) else { return Err(Error(format!("no surface {surface:?}"))) };
        pool.generation = generation;
        pool.texture_width = width;
        pool.texture_height = height;
        pool.textures = std::mem::take(&mut exported.textures);
        pool.busy = vec![false; pool.textures.len()];
        pool._keep = Some(exported);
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
            Ok(message) => Some(message),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(None),
        };
        let max = self.device.limits().max_texture_dimension_2d;
        while let Some(message) = next {
            match message {
                Some(HostToGuest::Resize { width, height, pixels_per_point, clear }) => {
                    if self.panel.resize(width, height, pixels_per_point, max)
                        && let Err(e) = self.new_pool(Surface::Panel, false)
                    {
                        log::error!("could not resize the shared textures: {e}");
                        self.closed = true;
                        events.push(GuestEvent::Close);
                        break;
                    }
                    events.push(GuestEvent::Resized { clear });
                }
                Some(HostToGuest::PartPlaced { role, width, height, pixels_per_point, room }) => {
                    let surface = Surface::Part(role);
                    let replace = match self.pool_mut(surface) {
                        Some(pool) => {
                            pool.room = room;
                            pool.resize(width, height, pixels_per_point, max)
                        }
                        None => {
                            let mut pool = Pool::new(surface, width.clamp(1, max), height.clamp(1, max), pixels_per_point);
                            pool.room = room;
                            self.parts.push(pool);
                            true
                        }
                    };
                    if replace && let Err(e) = self.new_pool(surface, false) {
                        log::error!("could not make the textures of part {role:?}: {e}");
                        self.closed = true;
                        events.push(GuestEvent::Close);
                        break;
                    }
                    events.push(GuestEvent::PartPlaced(role));
                }
                Some(HostToGuest::PartRemoved { role }) => {
                    self.parts.retain(|pool| pool.surface != Surface::Part(role) && pool.surface != Surface::Popups(role));
                    events.push(GuestEvent::PartRemoved(role));
                }
                Some(HostToGuest::FrameRelease { surface, generation, index }) => {
                    if let Some(pool) = self.pool_mut(surface)
                        && generation == pool.generation
                        && let Some(slot) = pool.busy.get_mut(index as usize)
                    {
                        *slot = false;
                    }
                }
                Some(HostToGuest::Input { events: input, focused, surface }) => events.push(GuestEvent::Input { events: input, focused, surface }),
                Some(HostToGuest::ToolSetsSet { enabled }) => events.push(GuestEvent::ToolSets(enabled)),
                Some(HostToGuest::Welcome { .. }) => log::warn!("a second Welcome was ignored"),
                Some(HostToGuest::DrawNext { .. }) => events.push(GuestEvent::DrawNext),
                Some(HostToGuest::Save { serial }) => events.push(GuestEvent::Save { serial }),
                Some(HostToGuest::Run { serial, command, params }) => events.push(GuestEvent::Run { serial, command, params }),
                Some(HostToGuest::DesignOpened { serial, path, name, bodies }) => {
                    events.push(GuestEvent::Design(crate::design::DesignRequest::Opened { serial, path, name, bodies }));
                }
                Some(HostToGuest::DesignChanged { serial, path, bodies }) => {
                    events.push(GuestEvent::Design(crate::design::DesignRequest::Changed { serial, path, bodies }));
                }
                Some(HostToGuest::DesignClosed) => events.push(GuestEvent::Design(crate::design::DesignRequest::Closed)),
                Some(HostToGuest::Camera(camera)) => {
                    self.camera = camera.serial;
                    events.push(GuestEvent::Camera(camera));
                }
                Some(HostToGuest::View { serial, view }) => {
                    self.view = serial;
                    events.push(GuestEvent::View(view));
                }
                Some(HostToGuest::Look { serial, look }) => events.push(GuestEvent::Look { serial, look }),
                Some(HostToGuest::Shown { shown }) => {
                    self.panel_shown = shown;
                    events.push(GuestEvent::Shown(shown));
                }
                Some(HostToGuest::Close) | None => {
                    self.host_gone |= message.is_none();
                    self.closed = true;
                    events.push(GuestEvent::Close);
                    break;
                }
            }
            next = self.rx.try_recv().ok();
        }
        events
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

    /// Where placed part `role`'s popups may go, in its points (`PartPlaced`'s `room`, feature
    /// `popups`): the part alone when the host gave none.
    pub fn room_of(&self, role: Role) -> Option<[f32; 4]> {
        let pool = self.pool(Surface::Part(role))?;
        let part = [0.0, 0.0, pool.width as f32 / pool.pixels_per_point, pool.height as f32 / pool.pixels_per_point];
        Some(pool.room.unwrap_or(part))
    }

    /// Part `role`'s popups now cover `rect` (in its points; `None`: none is open): tell the host
    /// when that changed, and have textures of that size ready on `Surface::Popups(role)`.
    pub fn show_popups(&mut self, role: Role, rect: Option<[f32; 4]>) -> Result<()> {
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
            self.send(&GuestToHost::PopupsShown { role, rect })?;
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
    /// Returns at once. The GPU waiter thread sends `FrameReady` when that submission's work is
    /// done, so the host never samples a half-drawn texture and this thread does not wait for the
    /// GPU: it goes on with input and the next frame while the GPU draws this one. The texture is
    /// busy from here until the host releases it.
    pub fn present_on(&mut self, surface: Surface, index: usize, submission: wgpu::SubmissionIndex) -> Result<()> {
        self.present_framed(surface, index, submission, 0)
    }

    fn present_framed(&mut self, surface: Surface, index: usize, submission: wgpu::SubmissionIndex, camera: u32) -> Result<()> {
        let Some(pool) = self.pool_mut(surface) else { return Err(Error(format!("no surface {surface:?}"))) };
        let Some(slot) = pool.busy.get_mut(index) else { return Err(Error(format!("no texture {index} on {surface:?}"))) };
        *slot = true;
        let ready =
            GuestToHost::FrameReady { surface, camera, generation: pool.generation, index: index as u32, width: pool.width, height: pool.height };
        let frame = Submitted { submission, at: Instant::now(), ready };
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

    fn send(&self, message: &GuestToHost) -> Result<()> {
        self.send_with_fds(message, &[])
    }

    fn send_with_fds(&self, message: &GuestToHost, fds: &[channel::Fd]) -> Result<()> {
        let mut tx = self.tx.lock().map_err(|_| Error("the channel's lock was poisoned".into()))?;
        tx.send_with_fds(message, fds)?;
        Ok(())
    }

    /// Tell the host the user changed tool sets from inside the guest.
    pub fn tool_sets_changed(&mut self, enabled: Vec<String>) -> Result<()> {
        self.send(&GuestToHost::ToolSetsChanged { enabled })?;
        Ok(())
    }

    /// Answer the host's [`GuestEvent::Save`] number `serial`.
    pub fn saved(&mut self, serial: u32, outcome: SaveOutcome) -> Result<()> {
        self.send(&GuestToHost::Saved { serial, outcome })?;
        Ok(())
    }

    /// Answer the host's [`GuestEvent::Run`] number `serial`.
    pub fn ran(&mut self, serial: u32, result: std::result::Result<serde_json::Value, String>) -> Result<()> {
        self.send(&GuestToHost::Ran { serial, result })?;
        Ok(())
    }

    /// Answer the host's design message number `serial`: `Ok` when the design was opened.
    pub fn design_answer(&mut self, serial: u32, result: std::result::Result<(), String>) -> Result<()> {
        let message = match result {
            Ok(()) => GuestToHost::DesignTaken { serial },
            Err(reason) => GuestToHost::DesignRefused { serial, reason },
        };
        self.send(&message)
    }

    /// The user changed the view in the app's viewport (feature `view`). It answers the last host
    /// view taken, so a host that sent a newer one since drops it.
    pub fn view_changed(&mut self, view: crate::protocol::ViewState) -> Result<()> {
        self.send(&GuestToHost::ViewChanged { serial: self.view, view })
    }

    /// Tell the host whether the app took its look number `serial` (feature `look`).
    pub fn look_taken(&mut self, serial: u32, result: std::result::Result<(), String>) -> Result<()> {
        self.send(&GuestToHost::LookTaken { serial, result })
    }

    /// Ask the host for one [`GuestEvent::DrawNext`].
    pub fn request_frame(&mut self) -> Result<()> {
        self.send(&GuestToHost::RequestFrame)?;
        Ok(())
    }

    pub fn goodbye(&mut self) {
        let _ = self.send(&GuestToHost::Goodbye);
    }
}

/// A frame on its way through the GPU: what to tell the host once `submission` is done.
struct Submitted {
    submission: wgpu::SubmissionIndex,
    at: Instant,
    ready: GuestToHost,
}

/// The thread that waits for each presented frame's GPU work and then sends its `FrameReady`, in
/// the order the frames were presented (the queue finishes them in that order). It ends when the
/// guest goes away.
fn spawn_gpu_waiter(device: wgpu::Device, tx: Arc<Mutex<Sender>>, gpu_time_us: Arc<AtomicU64>) -> Result<mpsc::Sender<Submitted>> {
    let (frames, arrived) = mpsc::channel::<Submitted>();
    std::thread::Builder::new()
        .name("craft-embed GPU waiter".into())
        .spawn(move || {
            for frame in arrived {
                let wait = wgpu::PollType::Wait { submission_index: Some(frame.submission), timeout: None };
                if let Err(e) = device.poll(wait) {
                    log::warn!("waiting for the GPU failed: {e}");
                }
                let micros = u64::try_from(frame.at.elapsed().as_micros()).unwrap_or(u64::MAX);
                gpu_time_us.store(micros, Ordering::Relaxed);
                let Ok(mut tx) = tx.lock() else { break };
                if let Err(e) = tx.send(&frame.ready) {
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
