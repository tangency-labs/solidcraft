//! The host role: an app that shows another app in one of its panels.
//!
//! The host starts the guest as a child process, opens the textures the guest announces on its
//! own wgpu device, and keeps track of which one holds the latest finished frame.

use std::process::{Child, Command};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::Result;
use crate::channel::{self, Fd, Sender};
use crate::protocol::{
    AdapterId, COMMANDS, Camera, DESIGN, DOCUMENT, GuestToHost, HostToGuest, LAYER3D, LOOK, Look, PROTOCOL_VERSION, Part, Role, SURFACES,
    SaveOutcome, Surface, ToolSet, VIEW, ViewState,
};
use crate::surface::{self, ImportSource, SharedTexture};

/// What the host tells a guest at `Welcome`.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// Panel size in physical pixels.
    pub width: u32,
    pub height: u32,
    pub pixels_per_point: f32,
    pub dark_mode: bool,
    /// Tool sets to show. Empty means the guest's own embedded default.
    pub tool_sets: Vec<String>,
}

#[derive(Debug)]
pub enum HostEvent {
    /// The guest said hello and has been welcomed.
    Connected {
        app: String,
        tool_sets: Vec<ToolSet>,
    },
    /// A new frame is ready; see [`Host::frame`].
    Frame,
    ToolSetsChanged(Vec<String>),
    /// Something failed that the session survives (for example a texture pool that had already
    /// been replaced by the time we tried to open it).
    Warning(String),
    /// The guest is gone: it closed, crashed, or broke the protocol. The panel should say so
    /// and offer a restart.
    Exited(String),
    /// The guest's answer to [`Host::save`] number `serial`.
    Saved {
        serial: u32,
        outcome: SaveOutcome,
    },
    /// The guest's answer to [`Host::set_design`] number `serial`: `Ok` when it opened the design.
    Design {
        serial: u32,
        result: std::result::Result<(), String>,
    },
    /// The guest's answer to [`Host::run`] number `serial`.
    Ran {
        serial: u32,
        result: std::result::Result<serde_json::Value, String>,
    },
    /// The user changed the view in the guest's viewport (feature `view`): the host takes it as its
    /// own. One that answered an older [`Host::set_view`] than the last is not reported.
    View(ViewState),
    /// The guest took the host's look number `serial`, or could not (feature `look`).
    LookTaken {
        serial: u32,
        result: std::result::Result<(), String>,
    },
}

/// The frame currently on show.
pub struct Frame {
    /// Changes whenever a different texture is on show; use it to key a texture registration.
    pub key: (u32, u32),
    pub view: wgpu::TextureView,
    /// The part of the texture the frame fills, from its top-left, in physical pixels.
    pub width: u32,
    pub height: u32,
    /// The whole texture, which is usually larger than the frame.
    pub texture_width: u32,
    pub texture_height: u32,
    /// The serial of the camera a `Layer3d` frame was drawn from; 0 for other surfaces.
    pub camera: u32,
}

/// One of the guest's surfaces as the host holds it: its textures and the frame on show.
impl Placed {
    /// The `PartPlaced` that tells the guest how this part is placed.
    fn message(&self) -> HostToGuest {
        let (width, height, pixels_per_point) = self.size;
        HostToGuest::PartPlaced { role: self.role, width, height, pixels_per_point, room: self.room }
    }
}

/// A part placed on its own (feature `surfaces`): the size and room it was placed with, its frames,
/// and its popups' frames and where they are (feature `popups`).
struct Placed {
    role: Role,
    size: (u32, u32, f32),
    room: Option<[f32; 4]>,
    view: View,
    popups: View,
    popups_at: Option<[f32; 4]>,
}

#[derive(Default)]
struct View {
    pool: Vec<SharedTexture>,
    pool_size: (u32, u32),
    generation: u32,
    frame: Option<Frame>,
}

pub struct Host {
    child: Child,
    tx: Sender,
    rx: mpsc::Receiver<Option<(GuestToHost, Vec<Fd>)>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Textures no longer on show, as their surface and key, sent here by the queue once every GPU
    /// command submitted when they were replaced has finished: only then can the guest draw into them.
    released_tx: mpsc::Sender<(Surface, (u32, u32))>,
    released_rx: mpsc::Receiver<(Surface, (u32, u32))>,
    adapter: AdapterId,
    config: HostConfig,
    /// The part of the panel the host's controls leave uncovered, last sent ([`Host::set_clear`]).
    clear: Option<[f32; 4]>,
    panel: View,
    /// The parts placed on their own (feature `surfaces`), with the size they were placed at.
    parts: Vec<Placed>,
    /// The parts the guest offered in `Hello`.
    offered: Vec<Part>,
    frame_rate: crate::stats::FrameRate,
    connected: bool,
    /// The guest asked for a `DrawNext` that has not been sent yet.
    frame_requested: bool,
    started: Instant,
    exited: bool,
    /// The features the guest listed in `Hello`, with their versions.
    features: Vec<(String, u32)>,
    /// The serial of the last `Save`, `Run` or design message sent.
    save_serial: u32,
    /// The design file last named to the guest (feature `design`).
    design: Option<String>,
    /// The camera last sent (feature `layer3d`), and its serial.
    camera: Option<Camera>,
    camera_serial: u32,
    /// The view last sent or taken (feature `view`), and the serial of the last `View` sent.
    view: Option<ViewState>,
    view_serial: u32,
    /// The look last sent (feature `look`), and its serial.
    look: Option<Look>,
    look_serial: u32,
    /// Whether the host shows the panel, as last told to the guest.
    shown: bool,
    /// Whether the panel's frame on show was drawn since the panel was last shown: until then it is
    /// what the guest drew before it was hidden (another design, another view).
    panel_fresh: bool,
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
        let (child, tx, mut receiver) = channel::spawn(command)?;
        let (released_tx, released_rx) = mpsc::channel();
        let (forward, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("craft-embed host reader".into())
            .spawn(move || {
                loop {
                    let received = receiver.recv_with_fds::<GuestToHost>();
                    let done = received.is_err();
                    if let Err(e) = &received {
                        log::info!("guest channel closed: {e}");
                    }
                    if forward.send(received.ok()).is_err() {
                        break;
                    }
                    wake();
                    if done {
                        break;
                    }
                }
            })
            .map_err(|e| crate::Error(format!("could not start the reader thread: {e}")))?;
        Ok(Host {
            child,
            tx,
            rx,
            device: device.clone(),
            queue: queue.clone(),
            released_tx,
            released_rx,
            adapter: AdapterId::of(adapter),
            config,
            clear: None,
            panel: View::default(),
            parts: Vec::new(),
            offered: Vec::new(),
            frame_rate: crate::stats::FrameRate::new("host: guest frames received"),
            connected: false,
            frame_requested: false,
            started: Instant::now(),
            exited: false,
            features: Vec::new(),
            save_serial: 0,
            design: None,
            camera: None,
            camera_serial: 0,
            view: None,
            view_serial: 0,
            look: None,
            look_serial: 0,
            shown: true,
            panel_fresh: false,
        })
    }

    /// Handle everything the guest sent since the last call. Never blocks.
    pub fn poll(&mut self) -> Vec<HostEvent> {
        let mut events = Vec::new();
        self.send_releases(&mut events);
        while !self.exited {
            let Ok(message) = self.rx.try_recv() else { break };
            let Some((message, fds)) = message else {
                self.exit(&mut events, "the guest closed its end of the channel");
                break;
            };
            match message {
                GuestToHost::Hello { protocol, app, tool_sets, features, parts } => {
                    if protocol != PROTOCOL_VERSION {
                        self.exit(&mut events, &format!("the guest speaks protocol {protocol}, this host {PROTOCOL_VERSION}"));
                        break;
                    }
                    let welcome = HostToGuest::Welcome {
                        protocol: PROTOCOL_VERSION,
                        adapter: self.adapter.clone(),
                        width: self.config.width,
                        height: self.config.height,
                        pixels_per_point: self.config.pixels_per_point,
                        dark_mode: self.config.dark_mode,
                        tool_sets: self.config.tool_sets.clone(),
                    };
                    self.send(&mut events, &welcome);
                    self.connected = true;
                    self.features = features;
                    self.offered = if self.speaks(SURFACES) { parts } else { Vec::new() };
                    // Parts placed before the guest said hello: the ones it offered.
                    let offered = &self.offered;
                    self.parts.retain(|placed| offered.iter().any(|part| part.role == placed.role));
                    let early: Vec<HostToGuest> = self.parts.iter().map(Placed::message).collect();
                    for message in early {
                        self.send(&mut events, &message);
                    }
                    // The part of the panel the host's controls leave uncovered, said before the
                    // guest said hello.
                    if self.clear.is_some() {
                        self.send_resize();
                    }
                    events.push(HostEvent::Connected { app, tool_sets });
                }
                GuestToHost::SurfaceSet { surface, generation, width, height, textures } => {
                    let source = ImportSource { guest: &self.child };
                    let imported = surface::import_pool(&self.device, width, height, &textures, fds, &source);
                    match (imported, self.view_mut(surface)) {
                        (Ok(pool), Some(view)) => {
                            // The frame on show keeps its own reference to its texture, so the
                            // old pool can go.
                            view.pool = pool;
                            view.pool_size = (width, height);
                            view.generation = generation;
                        }
                        // A part removed since the guest made its textures.
                        (Ok(_), None) => {}
                        (Err(e), _) => events.push(HostEvent::Warning(format!("could not open the guest's textures: {e}"))),
                    }
                }
                GuestToHost::FrameReady { surface, camera, generation, index, width, height } => {
                    let Some(view) = self.view_mut(surface) else { continue };
                    if generation != view.generation {
                        continue; // A frame of a pool we never opened or have replaced.
                    }
                    let Some(texture) = view.pool.get(index as usize) else {
                        self.exit(&mut events, "the guest named a texture it never announced");
                        break;
                    };
                    if width == 0 || height == 0 || width > view.pool_size.0 || height > view.pool_size.1 {
                        self.exit(&mut events, "the guest sent a frame larger than its texture");
                        break;
                    }
                    let shown = Frame {
                        key: (generation, index),
                        view: texture.view.clone(),
                        width,
                        height,
                        texture_width: view.pool_size.0,
                        texture_height: view.pool_size.1,
                        camera,
                    };
                    let previous = view.frame.replace(shown);
                    if surface == Surface::Panel {
                        self.frame_rate.frame(&[]);
                        self.panel_fresh |= self.shown;
                    }
                    if let Some(previous) = previous {
                        self.release_when_done(surface, previous.key);
                    }
                    events.push(HostEvent::Frame);
                }
                GuestToHost::PopupsShown { role, rect } => {
                    if let Some(placed) = self.parts.iter_mut().find(|placed| placed.role == role) {
                        placed.popups_at = rect;
                    }
                    events.push(HostEvent::Frame);
                }
                GuestToHost::ToolSetsChanged { enabled } => events.push(HostEvent::ToolSetsChanged(enabled)),
                GuestToHost::Goodbye => {
                    self.exit(&mut events, "the guest closed");
                    break;
                }
                GuestToHost::RequestFrame => self.frame_requested = true,
                GuestToHost::Saved { serial, outcome } => events.push(HostEvent::Saved { serial, outcome }),
                GuestToHost::Ran { serial, result } => events.push(HostEvent::Ran { serial, result }),
                GuestToHost::DesignTaken { serial } => events.push(HostEvent::Design { serial, result: Ok(()) }),
                GuestToHost::DesignRefused { serial, reason } => events.push(HostEvent::Design { serial, result: Err(reason) }),
                // A change made after the host's last view: the host's now. One made before it is
                // overtaken by the host's.
                GuestToHost::ViewChanged { serial, view } if serial == self.view_serial => {
                    self.view = Some(view);
                    events.push(HostEvent::View(view));
                }
                GuestToHost::LookTaken { serial, result } => {
                    events.push(HostEvent::LookTaken { serial, result });
                }
                GuestToHost::ViewChanged { .. } => {}
            }
        }
        events
    }

    fn exit(&mut self, events: &mut Vec<HostEvent>, reason: &str) {
        if !self.exited {
            self.exited = true;
            events.push(HostEvent::Exited(reason.to_owned()));
        }
    }

    fn send(&mut self, events: &mut Vec<HostEvent>, message: &HostToGuest) {
        if self.exited {
            return;
        }
        if let Err(e) = self.tx.send(message) {
            self.exit(events, &format!("the guest stopped listening ({e})"));
        }
    }

    /// Send without anywhere to report a failure; the next `poll` reports the closed channel.
    fn send_quietly(&mut self, message: &HostToGuest) {
        if self.connected && !self.exited {
            let _ = self.tx.send(message);
        }
    }

    /// Give a texture back to the guest once the host's GPU is done with it. The frames that drew
    /// it have all been submitted by now (it is replaced while the host reads the guest's
    /// messages, before it draws again), so the queue's next "work done" covers the last of them.
    fn release_when_done(&self, surface: Surface, key: (u32, u32)) {
        let released = self.released_tx.clone();
        self.queue.on_submitted_work_done(move || {
            let _ = released.send((surface, key));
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

    /// Send `FrameRelease` for every texture the GPU has finished with. Checks the device without
    /// waiting, so the queue's callbacks run even in a host that never polls the device itself.
    fn send_releases(&mut self, events: &mut Vec<HostEvent>) {
        if let Err(e) = self.device.poll(wgpu::PollType::Poll) {
            events.push(HostEvent::Warning(format!("checking the GPU for finished work failed: {e}")));
        }
        while let Ok((surface, (generation, index))) = self.released_rx.try_recv() {
            self.send(events, &HostToGuest::FrameRelease { surface, generation, index });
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
        if self.connected && !self.offered.iter().any(|part| part.role == role) {
            return;
        }
        let size = (width.max(1), height.max(1), pixels_per_point);
        match self.parts.iter_mut().find(|placed| placed.role == role) {
            Some(placed) if (placed.size, placed.room) == (size, room) => return,
            Some(placed) => {
                placed.size = size;
                placed.room = room;
            }
            None => self.parts.push(Placed { role, size, room, view: View::default(), popups: View::default(), popups_at: None }),
        }
        if let Some(message) = self.parts.iter().find(|placed| placed.role == role).map(Placed::message) {
            self.send_quietly(&message);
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
        let before = self.parts.len();
        self.parts.retain(|placed| placed.role != role);
        if self.parts.len() != before {
            self.send_quietly(&HostToGuest::PartRemoved { role });
        }
    }

    /// Forward input for `surface`, already translated into its coordinates.
    pub fn send_input_to(&mut self, surface: Surface, events: Vec<egui::Event>, focused: bool) {
        self.send_quietly(&HostToGuest::Input { events, focused, surface });
    }

    pub fn is_connected(&self) -> bool {
        self.connected && !self.exited
    }

    pub fn has_exited(&self) -> bool {
        self.exited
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
    /// `[x, y, width, height]` in the panel's points (`None`: all of it); see `Resize`. Cheap to
    /// call every frame: it only sends when something changed.
    pub fn set_clear(&mut self, clear: Option<[f32; 4]>) {
        if clear == self.clear {
            return;
        }
        self.clear = clear;
        self.send_resize();
    }

    fn send_resize(&mut self) {
        let HostConfig { width, height, pixels_per_point, .. } = self.config;
        self.send_quietly(&HostToGuest::Resize { width, height, pixels_per_point, clear: self.clear });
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
        if self.frame_requested && self.connected && !self.exited {
            self.frame_requested = false;
            let time_ms = u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX);
            self.send_quietly(&HostToGuest::DrawNext { time_ms });
        }
    }

    /// Forward input, already translated into the panel's coordinates.
    pub fn send_input(&mut self, events: Vec<egui::Event>, focused: bool) {
        self.send_input_to(Surface::Panel, events, focused);
    }

    pub fn set_tool_sets(&mut self, enabled: Vec<String>) {
        self.config.tool_sets = enabled.clone();
        self.send_quietly(&HostToGuest::ToolSetsSet { enabled });
    }

    /// Whether the guest speaks `feature` (a name such as [`DOCUMENT`]'s) at `version` or later.
    pub fn speaks(&self, feature: (&str, u32)) -> bool {
        self.features.iter().any(|(name, version)| name == feature.0 && *version >= feature.1)
    }

    /// Ask the guest to save its work, as the user just saved in the host. Returns the serial its
    /// [`HostEvent::Saved`] answer will carry. Refused when the guest is not connected or does not
    /// speak feature [`DOCUMENT`].
    pub fn save(&mut self) -> Result<u32> {
        if !self.is_connected() {
            return Err(crate::Error("the guest is not running".into()));
        }
        if !self.speaks(DOCUMENT) {
            return Err(crate::Error("this version of the guest cannot save from the host".into()));
        }
        self.save_serial = self.save_serial.wrapping_add(1);
        let serial = self.save_serial;
        self.tx.send(&HostToGuest::Save { serial }).map_err(|e| crate::Error(format!("the guest stopped listening ({e})")))?;
        Ok(serial)
    }

    /// Run the guest's command `command` with `params`, as its own control channel would. Returns
    /// the serial its [`HostEvent::Ran`] answer will carry. Refused when the guest is not connected
    /// or does not speak feature [`COMMANDS`].
    pub fn run(&mut self, command: &str, params: serde_json::Value) -> Result<u32> {
        if !self.is_connected() {
            return Err(crate::Error("the guest is not running".into()));
        }
        if !self.speaks(COMMANDS) {
            return Err(crate::Error("this version of the guest cannot run commands from the host".into()));
        }
        self.save_serial = self.save_serial.wrapping_add(1);
        let serial = self.save_serial;
        let message = HostToGuest::Run { serial, command: command.to_owned(), params };
        self.tx.send(&message).map_err(|e| crate::Error(format!("the guest stopped listening ({e})")))?;
        Ok(serial)
    }

    /// Name the host's design file as the guest's geometry (feature `design`): `DesignOpened` the
    /// first time or for another file, `DesignChanged` after, for the same file changed. `bodies`:
    /// the bodies the user works on (empty: all). Returns the serial of the guest's
    /// [`HostEvent::Design`] answer. Refused when the guest is not connected or does not speak
    /// [`DESIGN`].
    pub fn set_design(&mut self, path: &str, name: &str, bodies: Vec<String>) -> Result<u32> {
        if !self.is_connected() {
            return Err(crate::Error("the guest is not running".into()));
        }
        if !self.speaks(DESIGN) {
            return Err(crate::Error("this version of the guest cannot take the host's design".into()));
        }
        self.save_serial = self.save_serial.wrapping_add(1);
        let serial = self.save_serial;
        let message = if self.design.as_deref() == Some(path) {
            HostToGuest::DesignChanged { serial, path: path.to_owned(), bodies }
        } else {
            HostToGuest::DesignOpened { serial, path: path.to_owned(), name: name.to_owned(), bodies }
        };
        self.tx.send(&message).map_err(|e| crate::Error(format!("the guest stopped listening ({e})")))?;
        self.design = Some(path.to_owned());
        Ok(serial)
    }

    /// The host's camera, for the `Layer3d` part (feature `layer3d`). Cheap to call every frame: it
    /// only sends when the camera moved, and only to a guest that speaks [`LAYER3D`].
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
        self.send_quietly(&HostToGuest::Camera(camera));
        self.frame_requested = false;
        Some(self.camera_serial)
    }

    /// Give the guest the host's look (feature `look`) when it differs from the last one sent.
    /// Returns the `Look`'s serial; `None` when nothing was sent (the same look, or a guest that
    /// does not speak [`LOOK`] or has not said hello yet). Cheap to call every frame.
    pub fn set_look(&mut self, look: &Look) -> Option<u32> {
        if self.look.as_ref() == Some(look) || !self.speaks(LOOK) {
            return None;
        }
        self.look_serial = self.look_serial.wrapping_add(1);
        self.look = Some(look.clone());
        self.send_quietly(&HostToGuest::Look { serial: self.look_serial, look: look.clone() });
        Some(self.look_serial)
    }

    /// Give the guest the host's view (feature `view`), when it differs from the last one sent or
    /// taken from the guest. Returns the `View`'s serial; `None` when nothing was sent (the same
    /// view, or a guest that does not speak [`VIEW`]).
    pub fn set_view(&mut self, view: ViewState) -> Option<u32> {
        if self.view == Some(view) || !self.speaks(VIEW) {
            return None;
        }
        self.view_serial = self.view_serial.wrapping_add(1);
        self.view = Some(view);
        self.send_quietly(&HostToGuest::View { serial: self.view_serial, view });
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
            if drawn || self.exited || Instant::now() >= deadline {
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
            self.panel_fresh &= !shown;
            self.send_quietly(&HostToGuest::Shown { shown });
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
        if self.design.take().is_some() && self.speaks(DESIGN) {
            self.send_quietly(&HostToGuest::DesignClosed);
        }
    }

    /// Ask the guest to close. It answers by exiting, which `poll` reports as `Exited`.
    pub fn close(&mut self) {
        self.send_quietly(&HostToGuest::Close);
    }
}

impl Drop for Host {
    /// Never leave a guest running without its host: ask it to close, give it a moment, then
    /// end it.
    fn drop(&mut self) {
        let _ = self.tx.send(&HostToGuest::Close);
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
