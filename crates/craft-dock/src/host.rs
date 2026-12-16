//! The host on the desktop: the guest is a child process, and its pixels come as textures shared
//! on the host's GPU. Every feature is the session's ([`HostSession`], the same on the web); this
//! is the desktop's link: starting the guest, the channel, opening the textures the guest adds on
//! the host's device and keeping each surface's latest finished frame, and forwarding input.

use std::collections::{HashMap, HashSet};
use std::process::{Child, Command};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::envelope::Envelope;
use crate::host_session::{HostSession, Presented};
use crate::protocol::{
    ALL, AdapterId, Camera, DESKTOP_PRESENTATION, FrameNext, FrameReady, GuestNote, HostNote, Role, Size, Surface, TextureAdded, TextureId,
};
use crate::session::{Empty, Peer};
use crate::surface::{self, ImportSource, SharedTexture};
use crate::transport::desktop::{self, Fd, Sender};
use crate::transport::{MessageReceiver, Received};
use crate::{Error, Result};

pub use crate::host_session::{DesignId, HostConfig, HostEvent, MOVE_TIMEOUT};
pub use crate::session::CLOSE_GRACE;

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

/// The frames of a part placed on its own, and its popups' frames and where they are (feature
/// `popups`).
struct PartFrames {
    role: Role,
    frame: Option<Frame>,
    popups: Option<Frame>,
    popups_at: Option<[f32; 4]>,
}

pub struct Host {
    /// The guest process; taken by the reaper when the host goes.
    child: Option<Child>,
    session: HostSession<Sender>,
    rx: mpsc::Receiver<Received<Envelope, Fd>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Textures no longer on show, by the guest's id and their key, sent here by the queue once
    /// every GPU command submitted when they were replaced has finished: only then can the guest
    /// draw into them.
    released_tx: mpsc::Sender<(u32, u64)>,
    released_rx: mpsc::Receiver<(u32, u64)>,
    /// The guest's textures, by its id.
    textures: HashMap<u32, Imported>,
    /// The ids of textures that could not be opened: their frames are skipped.
    unopened: HashSet<u32>,
    last_key: u64,
    panel: Option<Frame>,
    parts: Vec<PartFrames>,
    frame_rate: crate::stats::FrameRate,
    /// The guest asked for a `frame.next` that has not been sent yet.
    frame_requested: bool,
    started: Instant,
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
    /// Whether the guest was in a window of its own at the last poll: back from it, it has no
    /// keyboard until the host's next input gives it one.
    was_undocked: bool,
    /// Bumped when the guest's session starts.
    serial: u64,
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
        let session = HostSession::new(Peer::awaiting_hello(tx), config, ALL, DESKTOP_PRESENTATION, Some(AdapterId::of(adapter)), Some(MOVE_TIMEOUT));
        Ok(Host {
            child: Some(child),
            session,
            rx,
            device: device.clone(),
            queue: queue.clone(),
            released_tx,
            released_rx,
            textures: HashMap::new(),
            unopened: HashSet::new(),
            last_key: 0,
            panel: None,
            parts: Vec::new(),
            frame_rate: crate::stats::FrameRate::new("host: guest frames received"),
            frame_requested: false,
            started: Instant::now(),
            panel_fresh: false,
            focused: HashSet::new(),
            kept: Vec::new(),
            focus_sent: false,
            modifiers: egui::Modifiers::NONE,
            was_undocked: false,
            serial: 0,
        })
    }

    /// Start `app`, wherever it is on this computer ([`crate::locate::locate`]), as a guest drawing
    /// on the window's GPU (`render_state`, which its textures are opened on): [`Host::spawn`].
    /// Returns the host and the program.
    pub fn start(
        app: &crate::locate::Known,
        config: HostConfig,
        render_state: Option<&egui_wgpu::RenderState>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<(Host, String)> {
        let render_state = render_state.ok_or_else(|| Error(format!("{} needs the GPU renderer, which this window is not using", app.label)))?;
        let program = crate::locate::locate(app)
            .ok_or_else(|| Error(format!("{} is not installed (set {} to its program to use a build of your own)", app.label, app.env)))?;
        let host = Host::spawn(Command::new(&program), &render_state.device, &render_state.queue, &render_state.adapter, config, wake)
            .map_err(|e| Error(format!("could not start {} ({}): {e}", app.label, program.display())))?;
        Ok((host, program.display().to_string()))
    }

    /// Whether `app` can be started here: it is on this computer.
    pub fn available(app: &crate::locate::Known) -> bool {
        crate::locate::locate(app).is_some()
    }

    /// The session: every feature, the same as on the web.
    pub fn session(&mut self) -> &mut HostSession<Sender> {
        &mut self.session
    }

    /// Read the session, as [`Host::with_session`] gives it.
    pub fn with_session_ref<T>(&self, act: impl FnOnce(&HostSession<Sender>) -> T) -> Option<T> {
        Some(act(&self.session))
    }

    /// Act through the session, as on the web, where a page may have none yet.
    pub fn with_session<T>(&mut self, act: impl FnOnce(&mut HostSession<Sender>) -> T) -> Option<T> {
        Some(act(&mut self.session))
    }

    /// The serial of the guest's session: one process, one session (the web's change as the guest
    /// moves between pages).
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// How far the guest is on its way to being shown, while it starts: a process says nothing
    /// before its session, so never.
    pub fn loading(&self) -> Option<crate::session::web::Loaded> {
        None
    }

    /// Whether the guest is ready to be shown: its session runs, it has drawn once (its
    /// `surface.drawn` follows that frame's `frame.ready`), and every part placed has a frame.
    pub fn is_ready(&self) -> bool {
        self.session.is_ready() && self.parts.iter().all(|part| part.frame.is_some())
    }

    /// Whether the guest is gone: it closed, crashed or broke the protocol.
    pub fn has_exited(&self) -> bool {
        self.session.has_exited()
    }

    /// Move the guest into a window of its own, at `rect` in screen points (where its panel was);
    /// its answer comes as [`HostEvent::Undocked`].
    pub fn undock(&mut self, rect: Option<[f32; 4]>) -> Result<u64> {
        self.session.undock(rect)
    }

    /// Take the guest back into the host's surfaces; its answer comes as [`HostEvent::Docked`].
    pub fn dock(&mut self) -> Result<u64> {
        self.session.dock()
    }

    /// Whether the guest is in a window of its own.
    pub fn is_undocked(&self) -> bool {
        self.session.is_undocked()
    }

    /// Whether the guest can move into a window of its own and back.
    pub fn movable(&self) -> bool {
        self.session.is_connected() && self.session.speaks(crate::undock::UNDOCK)
    }

    /// The guest's unsaved work, as its session said and the host's saves left it (feature
    /// `document`).
    pub fn work(&self) -> crate::document::GuestWork {
        self.session.work().clone()
    }

    /// The session, to read.
    pub fn session_ref(&self) -> &HostSession<Sender> {
        &self.session
    }

    /// Handle everything the guest sent since the last call. Never blocks.
    pub fn poll(&mut self) -> Vec<HostEvent> {
        let mut events = Vec::new();
        self.send_releases(&mut events);
        self.session.beat(Instant::now());
        events.extend(self.session.take_events());
        while !self.session.has_exited() {
            let Ok(received) = self.rx.try_recv() else { break };
            let presented = self.session.receive(received);
            events.extend(self.session.take_events());
            if let Some(presented) = presented {
                self.present(&mut events, presented);
                events.extend(self.session.take_events());
            }
        }
        self.serial += events.iter().filter(|event| matches!(event, HostEvent::Connected { .. })).count() as u64;
        // Back from its own window, the guest has no keyboard until the host's next input gives it.
        let undocked = self.session.is_undocked();
        if std::mem::replace(&mut self.was_undocked, undocked) && !undocked {
            self.focused.clear();
            self.focus_sent = false;
        }
        events
    }

    /// A note of the desktop's presentation: textures, frames and popups.
    fn present(&mut self, events: &mut Vec<HostEvent>, (note, fds): Presented<Fd>) {
        match note {
            GuestNote::TextureAdded(added) => self.add_texture(events, added, fds),
            GuestNote::TextureRemoved(TextureId { id }) => {
                // A texture on show stays on show until a newer frame: the frame keeps its memory.
                if self.textures.remove(&id).is_none() && !self.unopened.remove(&id) {
                    self.session.protocol_error(&format!("the guest removed texture {id}, which it never added"));
                }
            }
            GuestNote::FrameReady(ready) => self.frame_ready(events, ready),
            GuestNote::FrameRequest(Empty {}) => self.frame_requested = true,
            GuestNote::PopupsShown(shown) => {
                if let Some(part) = self.parts.iter_mut().find(|part| part.role == shown.role) {
                    part.popups_at = shown.rect;
                }
                events.push(HostEvent::Frame);
            }
            other => log::warn!("{} is not the presentation's", crate::session::Message::name(&other)),
        }
    }

    fn add_texture(&mut self, events: &mut Vec<HostEvent>, added: TextureAdded, fds: Vec<Fd>) {
        let TextureAdded { id, size, handle, .. } = added;
        if self.textures.contains_key(&id) || self.unopened.contains(&id) {
            return self.session.protocol_error(&format!("the guest added texture {id} twice"));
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
            return self.session.protocol_error(&format!("the guest named texture {id}, which it never added"));
        };
        if texture.held {
            return self.session.protocol_error(&format!("the guest drew into texture {id}, which the host holds"));
        }
        if size.width == 0 || size.height == 0 || size.width > texture.size.width || size.height > texture.size.height {
            return self.session.protocol_error("the guest sent a frame larger than its texture");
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
        let shown_now = self.session.shown();
        // A part removed since the guest drew it: the texture goes straight back.
        let Some(slot) = self.slot_mut(surface) else {
            self.release_when_done(id, shown.key);
            return;
        };
        let previous = slot.replace(shown);
        if surface == Surface::Panel {
            self.frame_rate.frame(&[]);
            self.panel_fresh |= shown_now;
        }
        if let Some(previous) = previous {
            self.release_when_done(previous.texture, previous.key);
        }
        events.push(HostEvent::Frame);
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

    fn slot(&self, surface: Surface) -> Option<&Option<Frame>> {
        match surface {
            Surface::Panel => Some(&self.panel),
            Surface::Part(role) => self.parts.iter().find(|part| part.role == role).map(|part| &part.frame),
            Surface::Popups(role) => self.parts.iter().find(|part| part.role == role).map(|part| &part.popups),
        }
    }

    fn slot_mut(&mut self, surface: Surface) -> Option<&mut Option<Frame>> {
        match surface {
            Surface::Panel => Some(&mut self.panel),
            Surface::Part(role) => self.parts.iter_mut().find(|part| part.role == role).map(|part| &mut part.frame),
            Surface::Popups(role) => self.parts.iter_mut().find(|part| part.role == role).map(|part| &mut part.popups),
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
            self.session.send(HostNote::TextureReleased(TextureId { id }));
        }
    }

    /// The panel's latest finished frame, if the guest has produced one.
    pub fn frame(&self) -> Option<&Frame> {
        self.panel.as_ref()
    }

    /// `surface`'s latest finished frame, if it is shown and the guest has drawn it.
    pub fn frame_of(&self, surface: Surface) -> Option<&Frame> {
        self.slot(surface)?.as_ref()
    }

    /// Whether the texture of key `key` ([`Frame::key`]) is still the guest's: a registration of one
    /// that is not can go once its frame is no longer on show.
    pub fn holds_texture(&self, key: u64) -> bool {
        self.textures.values().any(|texture| texture.key == key)
    }

    /// Show part `role` on its own ([`HostSession::place_part`]): from its next frame on the guest
    /// draws it into its own textures ([`Host::frame_of`]) and no longer inside the panel.
    pub fn place_part(&mut self, role: Role, width: u32, height: u32, pixels_per_point: f32, room: Option<[f32; 4]>) {
        // Each part has textures of its own: where it lies in a page is the web's.
        self.session.place_part(role, width, height, pixels_per_point, room, None);
        if self.session.is_placed(role) && !self.parts.iter().any(|part| part.role == role) {
            self.parts.push(PartFrames { role, frame: None, popups: None, popups_at: None });
        }
    }

    /// Part `role`'s open menus and tooltips (feature `popups`): where they are, in the part's points
    /// from its top-left corner, and their latest frame.
    pub fn popups_of(&self, role: Role) -> Option<([f32; 4], &Frame)> {
        let part = self.parts.iter().find(|part| part.role == role)?;
        Some((part.popups_at?, part.popups.as_ref()?))
    }

    /// Stop showing part `role` on its own: the guest draws it inside the panel again.
    pub fn remove_part(&mut self, role: Role) {
        self.session.remove_part(role);
        let Some(index) = self.parts.iter().position(|part| part.role == role) else { return };
        let part = self.parts.remove(index);
        for frame in [part.frame, part.popups].into_iter().flatten() {
            self.release_when_done(frame.texture, frame.key);
        }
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
                self.session.send(note);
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
        if any != self.focus_sent && self.session.is_connected() {
            self.focus_sent = any;
            self.session.send(HostNote::Focus(crate::protocol::Focus { focused: any }));
        }
    }

    /// Whether the guest has the keyboard: the keys go to it, and the host does not act on them
    /// itself (docs/docking-protocol.md, Input).
    pub fn guest_has_keyboard(&self) -> bool {
        self.session.is_connected() && self.session.shown() && !self.focused.is_empty()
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

    /// Call once at the start of every host frame while the guest runs, its panel shown or not
    /// (not while the window is minimized): when the guest asked for a frame, it is told to draw
    /// now. A guest whose panel is hidden draws only its placed parts, or nothing, in that pass, so
    /// it keeps up with what the host sends it (a design, a view) without drawing its panel.
    pub fn begin_frame(&mut self) {
        if self.frame_requested && self.session.is_connected() && !self.session.is_undocked() {
            self.frame_requested = false;
            let time_ms = u32::try_from(self.started.elapsed().as_millis()).unwrap_or(u32::MAX);
            self.session.send(HostNote::FrameNext(FrameNext { time_ms }));
        }
    }

    /// Forward input, already translated into the panel's coordinates.
    pub fn send_input(&mut self, events: Vec<egui::Event>, focused: bool) {
        self.send_input_to(Surface::Panel, events, focused);
    }

    /// The host's camera for the `Layer3d` part ([`HostSession::set_camera`]). Sending it grants
    /// the guest a frame (as [`Host::begin_frame`] does), so the layer for a moved camera is drawn
    /// at once, with no request in between.
    pub fn set_camera(&mut self, camera: Camera) -> Option<u32> {
        let sent = self.session.set_camera(camera);
        if sent.is_some() {
            self.frame_requested = false;
        }
        sent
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
            if drawn || self.session.has_exited() || Instant::now() >= deadline {
                return events;
            }
            std::thread::sleep(Duration::from_micros(250));
        }
    }

    /// Whether the host shows the panel (a host that shows only a guest's layer hides it): a
    /// guest with its panel hidden draws only its placed parts. Cheap to call every frame.
    pub fn set_shown(&mut self, shown: bool) {
        if !self.session.set_shown(shown) {
            return;
        }
        // A hidden guest has no keyboard: the next show takes it only with a click.
        if !shown {
            self.focused.clear();
            self.set_focused(Surface::Panel, false);
        }
        self.panel_fresh &= !shown;
    }

    /// Whether the panel has a frame the guest drew since its panel was last shown. Until it has,
    /// its frame on show is the one from before it was hidden (another design, another view), and a
    /// host that can shows its own view in its place ([`crate::panel::GuestPanel::place`]).
    pub fn panel_current(&self) -> bool {
        self.panel_fresh
    }
}

impl Drop for Host {
    /// Never leave a guest running without its host: ask it to close, and give it [`CLOSE_GRACE`]
    /// to keep its work and exit before it is ended, on a thread of its own, so the host's window
    /// goes on at once.
    fn drop(&mut self) {
        let asked = self.session.is_connected();
        if asked && let Err(e) = self.session.close() {
            log::debug!("the guest was not asked to close: {e}");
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
