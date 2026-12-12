//! The guest role: an app running inside another app's panel.
//!
//! A guest has no window. It opens a wgpu device on the host's GPU, creates a small pool of
//! shared textures, and for each frame draws into a free one and tells the host it is ready.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::channel::{self, Sender};
use crate::protocol::{AdapterId, GuestToHost, HostToGuest, PROTOCOL_VERSION, SaveOutcome, ToolSet};
use crate::surface::{self, POOL_SIZE, SharedTexture};
use crate::{Error, Result};

/// What the host asked for since the last call to [`Guest::wait`].
#[derive(Debug)]
pub enum GuestEvent {
    /// The panel changed size; the texture pool has already been replaced.
    Resized,
    Input {
        events: Vec<egui::Event>,
        focused: bool,
    },
    ToolSets(Vec<String>),
    /// The host is starting a frame that shows us: draw now (the answer to [`Guest::request_frame`]).
    DrawNext,
    /// The host asked us to close, or it is gone. Either way: save recovery state and exit.
    Close,
    /// The user saved in the host: save too, and answer with [`Guest::saved`] (feature `document`).
    Save { serial: u32 },
}

/// What device to ask the GPU for, given the adapter: the same function eframe's
/// `WgpuSetupCreateNew::device_descriptor` holds, so an app passes its window's own.
pub type DeviceDescriptor = std::sync::Arc<dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> + Send + Sync>;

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
    textures: Vec<SharedTexture>,
    /// Keeps platform share handles open for as long as the textures are in use.
    _pool_keep: Option<surface::ExportedPool>,
    /// A texture is busy from `present` until the host releases it.
    busy: Vec<bool>,
    generation: u32,
    /// The size of the pool's textures, at least the panel's (see [`pool_size_for`]).
    pool_width: u32,
    pool_height: u32,
    /// When the panel last changed size (or the guest started): once it has held its size for
    /// [`TRIM_AFTER`], larger textures are swapped for ones of exactly its size.
    resized_at: Option<Instant>,
    /// The panel's size in physical pixels: what a frame fills, from the textures' top-left.
    pub width: u32,
    pub height: u32,
    pub pixels_per_point: f32,
    pub dark_mode: bool,
    /// The tool sets the host asked for in `Welcome` (empty: use the embedded default).
    pub requested_tool_sets: Vec<String>,
    closed: bool,
    /// The host's end of the channel closed (it exited or crashed), as opposed to a `Close` it sent.
    host_gone: bool,
}

impl Guest {
    /// Connect to the host that started this process and complete the handshake.
    ///
    /// Blocks until the host has answered and the first texture pool has been sent.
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
        Self::connect_with(app, tool_sets, &[], device)
    }

    /// [`Guest::connect_with_device`], saying in `Hello` which `features` beyond the core messages
    /// the app speaks (such as [`crate::protocol::DOCUMENT`]), so the host may send their messages.
    pub fn connect_with(
        app: &str,
        tool_sets: Vec<ToolSet>,
        features: &[(&str, u32)],
        device: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
    ) -> Result<Guest> {
        let (mut tx, mut receiver) = channel::connect_to_host()?;
        let features = features.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect();
        tx.send(&GuestToHost::Hello { protocol: PROTOCOL_VERSION, app: app.to_owned(), tool_sets, features })?;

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
            textures: Vec::new(),
            _pool_keep: None,
            busy: Vec::new(),
            generation: 0,
            pool_width: 0,
            pool_height: 0,
            resized_at: Some(Instant::now()),
            width: width.max(1),
            height: height.max(1),
            pixels_per_point,
            dark_mode,
            requested_tool_sets: tool_sets,
            closed: false,
            host_gone: false,
        };
        guest.new_pool(false)?;
        Ok(guest)
    }

    /// Create a pool for the current panel size and announce it: with room to grow while the panel
    /// is being resized, or `exact`ly its size once it has settled. Any frame of the old pool the
    /// host still shows stays valid on its side: it holds its own reference to that memory.
    fn new_pool(&mut self, exact: bool) -> Result<()> {
        let max = self.device.limits().max_texture_dimension_2d;
        let (pool_width, pool_height) =
            if exact { (self.width, self.height) } else { (pool_size_for(self.width).min(max), pool_size_for(self.height).min(max)) };
        let mut pool = surface::export_pool(&self.device, pool_width, pool_height, POOL_SIZE)?;
        self.generation += 1;
        self.pool_width = pool_width;
        self.pool_height = pool_height;
        let message = GuestToHost::SurfaceSet { generation: self.generation, width: pool_width, height: pool_height, textures: pool.handles.clone() };
        let fds = std::mem::take(&mut pool.fds);
        self.send_with_fds(&message, &fds)?;
        drop(fds); // The host has its own copies now.
        self.textures = std::mem::take(&mut pool.textures);
        self.busy = vec![false; self.textures.len()];
        self._pool_keep = Some(pool);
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
        while let Some(message) = next {
            match message {
                Some(HostToGuest::Resize { width, height, pixels_per_point }) => {
                    let max = self.device.limits().max_texture_dimension_2d;
                    let (width, height) = (width.clamp(1, max), height.clamp(1, max));
                    self.width = width;
                    self.height = height;
                    self.pixels_per_point = pixels_per_point;
                    self.resized_at = Some(Instant::now());
                    // Most resizes stay inside the textures: the next frame just fills more or
                    // less of them. New textures only when the panel outgrows them, or shrinks
                    // to well under them.
                    let fits = |panel: u32, pool: u32| panel <= pool && pool_size_for(panel) >= pool;
                    if !(fits(width, self.pool_width) && fits(height, self.pool_height))
                        && let Err(e) = self.new_pool(false)
                    {
                        log::error!("could not resize the shared textures: {e}");
                        self.closed = true;
                        events.push(GuestEvent::Close);
                        break;
                    }
                    events.push(GuestEvent::Resized);
                }
                Some(HostToGuest::FrameRelease { generation, index }) => {
                    if generation == self.generation
                        && let Some(slot) = self.busy.get_mut(index as usize)
                    {
                        *slot = false;
                    }
                }
                Some(HostToGuest::Input { events: input, focused }) => events.push(GuestEvent::Input { events: input, focused }),
                Some(HostToGuest::ToolSetsSet { enabled }) => events.push(GuestEvent::ToolSets(enabled)),
                Some(HostToGuest::Welcome { .. }) => log::warn!("a second Welcome was ignored"),
                Some(HostToGuest::DrawNext { .. }) => events.push(GuestEvent::DrawNext),
                Some(HostToGuest::Save { serial }) => events.push(GuestEvent::Save { serial }),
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

    /// The size of the textures frames are drawn into, at least the panel's ([`Guest::width`]).
    pub fn texture_size(&self) -> (u32, u32) {
        (self.pool_width, self.pool_height)
    }

    /// A texture that is free to draw the next frame into, if the host has released one.
    pub fn acquire(&self) -> Option<usize> {
        self.busy.iter().position(|busy| !busy)
    }

    /// The render target of pool texture `index`.
    pub fn view(&self, index: usize) -> &wgpu::TextureView {
        &self.textures[index].view
    }

    /// Hand a drawn frame to the host: `submission` is what `queue.submit` returned for it.
    ///
    /// Returns at once. The GPU waiter thread sends `FrameReady` when that submission's work is
    /// done, so the host never samples a half-drawn texture and this thread does not wait for the
    /// GPU: it goes on with input and the next frame while the GPU draws this one. The texture is
    /// busy from here until the host releases it.
    pub fn present(&mut self, index: usize, submission: wgpu::SubmissionIndex) -> Result<()> {
        self.busy[index] = true;
        let frame = Submitted {
            submission,
            at: Instant::now(),
            ready: GuestToHost::FrameReady { generation: self.generation, index: index as u32, width: self.width, height: self.height },
        };
        self.gpu_waiter.send(frame).map_err(|_| Error("the GPU waiter thread has stopped".into()))
    }

    /// When the textures are due to be swapped for ones of exactly the panel's size, if they are
    /// larger than it: [`TRIM_AFTER`] after the last resize.
    pub fn trim_due(&self) -> Option<Instant> {
        let larger = (self.pool_width, self.pool_height) != (self.width, self.height);
        self.resized_at.filter(|_| larger).map(|at| at + TRIM_AFTER)
    }

    /// Swap larger textures for ones of exactly the panel's size once the panel has held its size
    /// for [`TRIM_AFTER`]: the multisampled and depth targets, the clear and the resolve then cover
    /// only what the panel shows. Returns whether it did, and so whether a frame must be drawn
    /// into the new textures.
    pub fn trim_textures(&mut self) -> Result<bool> {
        if !self.trim_due().is_some_and(|at| Instant::now() >= at) {
            return Ok(false);
        }
        self.resized_at = None;
        self.new_pool(true)?;
        Ok(true)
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
