//! OpenAxis input: Rotatrix's ball, read through Rotatrix's own desktop app, which serves its axes
//! to programs on this computer at `ws://localhost:6607` (docs/3d-mouse.md, "Rotatrix").
//!
//! With Preferences › Input › 3D mouse › "Navigate with a device app on this computer" on, a reader
//! thread connects there, quietly and again after any failure, says hello, subscribes to the six
//! axes and sums the ball's turn (each `frame`'s rates times the time since the last one). The egui
//! thread hands that on each frame as a 3D mouse's reading ([`cap_shares_frame`]) and its buttons
//! to the 3D mouse button jobs ([`buttons_hook`] through [`OpenAxis::buttons`]), so every 3D mouse
//! preference applies, as it does for the navigation bridge's `motion`. Only the axis stream is
//! used: the view moves by SolidCraft's own 3D mouse navigation, never by the server's camera.
//!
//! The connection is our own small WebSocket client and MessagePack reader and writer below,
//! written from the list of messages; no library of the server's maker is used.
//!
//! [`buttons_hook`]: solidcraft_ui_egui::space_mouse::buttons_hook

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use egui::Context;
use solidcraft_ui_egui::SolveApp;
use solidcraft_ui_egui::space_mouse::{ButtonSet, Buttons, OPENAXIS_DEVICE_PREFIX, cap_shares_frame, openaxis_device};

/// Where Rotatrix's app serves OpenAxis, on this computer only.
pub const PORT: u16 = 6607;
/// How long a connection attempt may take; the server is on this computer.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);
/// How long one read waits, so the reader sees a stop, a switch-off or a focus change soon.
const READ_WAKE: Duration = Duration::from_millis(50);
/// How long the server has to answer the WebSocket handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
/// The wait before trying again after a failed or ended connection.
const RETRY_AFTER: Duration = Duration::from_secs(1);
/// How often the client says it is still there; the server gives up after 5 s without it.
const HEARTBEAT: Duration = Duration::from_secs(1);
/// The largest message read; a server sending more is dropped and tried again later.
const MAX_MESSAGE: usize = 64 * 1024;
/// The longest server name kept, in characters.
const MAX_NAME: usize = 64;
/// The longest time one `frame` stands for: the first after a pause moves as far as this.
const MAX_FRAME_GAP: f64 = 0.05;
/// The ball's turn rate (radians a second) a 3D mouse's full deflection stands for: the view
/// turns about two radians a second at full deflection, so the view turns as far as the ball.
const FULL_RATE: f64 = 2.0;
/// How long after the ball last moved or a button last changed its device stays the 3D mouse read,
/// so a 3D mouse on USB works again when the ball rests.
const ACTIVE_FOR: Duration = Duration::from_secs(1);
/// The six axes asked for, in a 3D mouse's order.
const AXES: [&str; 6] = ["tx", "ty", "tz", "rx", "ry", "rz"];
/// The protocol version said in `hello`.
const PROTO: &str = "openaxis/1.0";

/// What the reader thread and the egui thread share.
#[derive(Debug, Default)]
struct Shared {
    /// Whether the user switched it on (the device-app setting); the reader connects only then.
    wanted: bool,
    /// Whether the window has focus, for the server's `focus`.
    focused: bool,
    /// The server's name once it answered `hello`.
    server: Option<String>,
    /// The ball's turn about each axis (tx, ty, tz, rx, ry, rz) since the egui thread last looked,
    /// in radians.
    turned: [f64; 6],
    /// Whether a `frame` came since the egui thread last looked.
    arrived: bool,
    /// When the ball last moved or a button last changed.
    active_at: Option<Instant>,
    /// The buttons down, by number from 1.
    down: ButtonSet,
    /// The buttons pressed since the egui thread last looked, even when let go again before it.
    taps: ButtonSet,
    /// Counts connections, so buttons held across a reconnect are not pressed again.
    generation: u32,
}

impl Shared {
    /// The 3D mouse key of the ball while its device is the one read: connected, wanted and used lately.
    fn reading(&self, now: Instant) -> Option<String> {
        if !self.wanted {
            return None;
        }
        let server = self.server.as_deref()?;
        let active = self.active_at.is_some_and(|at| now.saturating_duration_since(at) < ACTIVE_FOR);
        active.then(|| openaxis_device(server))
    }
}

fn lock(shared: &Mutex<Shared>) -> Option<MutexGuard<'_, Shared>> {
    shared.lock().ok()
}

/// The OpenAxis client: its reader thread and what it read.
pub struct OpenAxis {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// When the last frame took the ball's turn, for the time the next one stands for.
    last_frame: Option<Instant>,
}

impl OpenAxis {
    /// Starts the reader thread, which connects only while the setting is on.
    pub fn start(ctx: &Context) -> Self {
        Self::start_on(ctx, PORT)
    }

    fn start_on(ctx: &Context, port: u16) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (worker_shared, worker_stop, worker_ctx) = (Arc::clone(&shared), Arc::clone(&stop), ctx.clone());
        let thread = std::thread::Builder::new()
            .name("solidcraft-openaxis".into())
            .spawn(move || reader(port, &worker_ctx, &worker_shared, &worker_stop))
            .map_err(|error| log::warn!("OpenAxis: reader could not start: {error}"))
            .ok();
        Self { shared, stop, thread, last_frame: None }
    }

    /// Headless lifecycle tests do not start the reader.
    #[cfg(test)]
    pub fn inactive() -> Self {
        Self { shared: Arc::default(), stop: Arc::default(), thread: None, last_frame: None }
    }

    /// Whether the ball is the 3D mouse read now, so the 3D mouse reader waits.
    pub fn reads_3d_mouse(&self) -> bool {
        lock(&self.shared).is_some_and(|shared| shared.reading(Instant::now()).is_some())
    }

    /// The ball's buttons, for `buttons_hook`, while it is the 3D mouse read.
    pub fn buttons(&self) -> Option<Buttons> {
        let mut shared = lock(&self.shared)?;
        let device = shared.reading(Instant::now())?;
        let taps = std::mem::take(&mut shared.taps);
        Some(Buttons { device: Some(device), down: shared.down, taps, generation: shared.generation, ..Default::default() })
    }

    /// Each frame: passes the setting and the window's focus to the reader, names the server for
    /// Preferences when the navigation bridge has no app connected, and hands the ball's turn since
    /// the last frame to the view as a 3D mouse's reading.
    pub fn tick(&mut self, app: &mut SolveApp, ctx: &Context) {
        self.tick_at(app, ctx, Instant::now());
    }

    fn tick_at(&mut self, app: &mut SolveApp, ctx: &Context, now: Instant) {
        let wanted = app.preferences.nav_bridge_enabled;
        let focused = ctx.input(|i| i.focused);
        let Some((server, reading, turned, arrived)) = lock(&self.shared).map(|mut shared| {
            shared.wanted = wanted;
            shared.focused = focused;
            let turned = std::mem::take(&mut shared.turned);
            (shared.server.clone().filter(|_| wanted), shared.reading(now), turned, std::mem::take(&mut shared.arrived))
        }) else {
            return;
        };
        if app.space_mouse.bridge.is_none() {
            app.space_mouse.bridge = server;
        }
        // The turn taken above is what came since the last frame, read or not.
        let seconds = self.last_frame.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
        self.last_frame = Some(now);
        let Some(device) = reading else {
            if app.space_mouse.device.as_deref().is_some_and(|device| device.starts_with(OPENAXIS_DEVICE_PREFIX)) {
                app.space_mouse.device = None;
            }
            return;
        };
        cap_shares_frame(app, ctx, device, shares(turned, seconds), arrived, seconds);
    }
}

impl Drop for OpenAxis {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The ball's turn over `seconds` as shares of a 3D mouse's full deflection: its mean rate over
/// that time against [`FULL_RATE`]. No time (the first frame) is rest.
fn shares(turned: [f64; 6], seconds: f64) -> [f64; 6] {
    if seconds > 0.0 && seconds.is_finite() { turned.map(|angle| angle / seconds / FULL_RATE) } else { [0.0; 6] }
}

/// The reader thread: connects while wanted, tries again after a failure, until stopped.
fn reader(port: u16, ctx: &Context, shared: &Mutex<Shared>, stop: &AtomicBool) {
    let mut said_why = false;
    while !stop.load(Ordering::Relaxed) {
        if !lock(shared).is_some_and(|shared| shared.wanted) {
            std::thread::sleep(READ_WAKE);
            continue;
        }
        match connect(port) {
            Ok(stream) => {
                said_why = false;
                if let Err(error) = serve(stream, ctx, shared, stop) {
                    log::info!("OpenAxis: connection ended: {error}");
                }
                if let Some(mut shared) = lock(shared) {
                    *shared = Shared { wanted: shared.wanted, focused: shared.focused, generation: shared.generation, ..Shared::default() };
                }
                ctx.request_repaint();
            }
            // Rotatrix's app not running is the usual case: said once, not every second.
            Err(error) if !said_why => {
                said_why = true;
                log::debug!("OpenAxis: no server on port {port}: {error}");
            }
            Err(_) => {}
        }
        let until = Instant::now() + RETRY_AFTER;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(READ_WAKE);
        }
    }
}

/// Connects to the server on this computer, over IPv4 or else IPv6, and opens the WebSocket.
fn connect(port: u16) -> std::io::Result<Socket> {
    let stream = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), CONNECT_TIMEOUT)
        .or_else(|_| TcpStream::connect_timeout(&SocketAddr::from((Ipv6Addr::LOCALHOST, port)), CONNECT_TIMEOUT))?;
    stream.set_nodelay(true)?;
    Socket::open(stream, port)
}

/// One connection: hello, then the axes, frames and buttons until it ends, the setting goes off or
/// the reader is stopped, with a heartbeat and the window's focus sent along the way.
fn serve(mut socket: Socket, ctx: &Context, shared: &Mutex<Shared>, stop: &AtomicBool) -> std::io::Result<()> {
    if let Some(mut shared) = lock(shared) {
        shared.generation = shared.generation.wrapping_add(1);
    }
    socket.send(&hello(target_pid().as_deref()))?;
    let (mut order, mut last_t_us, mut sent_focus) = (Vec::<Option<usize>>::new(), None::<u64>, None::<bool>);
    let mut beat = Instant::now();
    // Until the server accepts the hello, the client sends nothing else (focus and heartbeats wait).
    let mut accepted = false;
    loop {
        let Some((wanted, focused)) = lock(shared).map(|shared| (shared.wanted, shared.focused)) else { return Ok(()) };
        if !wanted || stop.load(Ordering::Relaxed) {
            socket.close();
            return Ok(());
        }
        if accepted && sent_focus != Some(focused) {
            socket.send(&map(&[("type", Pack::str("focus")), ("focused", Pack::Bool(focused))]))?;
            sent_focus = Some(focused);
        }
        if accepted && beat.elapsed() >= HEARTBEAT {
            socket.send(&map(&[("type", Pack::str("heartbeat"))]))?;
            beat = Instant::now();
        }
        let Some(message) = socket.next()? else { continue };
        let Ok(Pack::Map(message)) = Pack::decode(&message) else { continue };
        let field = |key: &str| message.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v);
        match field("type").and_then(Pack::as_str) {
            Some("hello_ack") => {
                accepted = true;
                let name = field("server_name").and_then(Pack::as_str).map(clean_name).filter(|name| !name.is_empty());
                socket.send(&map(&[("type", Pack::str("subscribe")), ("axes", Pack::Array(AXES.iter().map(|a| Pack::str(a)).collect()))]))?;
                if let Some(mut shared) = lock(shared) {
                    shared.server = Some(name.unwrap_or_else(|| "OpenAxis".into()));
                }
                log::info!("OpenAxis: connected");
                ctx.request_repaint();
            }
            Some("axes") => {
                // Names this version doesn't know stay in the order (their values are skipped).
                order = match field("axes") {
                    Some(Pack::Array(names)) => {
                        names.iter().map(|name| name.as_str().and_then(|name| AXES.iter().position(|a| *a == name))).collect()
                    }
                    _ => Vec::new(),
                };
            }
            Some("frame") => {
                let t_us = field("t_us").and_then(Pack::as_u64);
                let dt = match (last_t_us, t_us) {
                    (Some(last), Some(now)) => now.saturating_sub(last) as f64 / 1_000_000.0,
                    _ => MAX_FRAME_GAP,
                }
                .min(MAX_FRAME_GAP);
                last_t_us = t_us;
                let Some(Pack::Array(values)) = field("values") else { continue };
                let mut turned = [0.0; 6];
                for (axis, value) in order.iter().zip(values) {
                    if let (Some(axis), Some(rate)) = (axis, value.as_f64().filter(|v| v.is_finite())) {
                        // A rate past ten turns a second is no hand's.
                        if let Some(slot) = turned.get_mut(*axis) {
                            *slot += rate.clamp(-60.0, 60.0) * dt;
                        }
                    }
                }
                if let Some(mut shared) = lock(shared) {
                    for (sum, add) in shared.turned.iter_mut().zip(turned) {
                        *sum += add;
                    }
                    shared.arrived = true;
                    if turned.iter().any(|v| *v != 0.0) {
                        shared.active_at = Some(Instant::now());
                    }
                }
                ctx.request_repaint();
            }
            Some("buttons") => {
                let mask = field("buttons").and_then(Pack::as_u64).unwrap_or(0);
                if let Some(mut shared) = lock(shared) {
                    let down = mask_buttons(mask);
                    let pressed = down.minus(shared.down);
                    for number in pressed.iter() {
                        shared.taps.insert(number);
                    }
                    if down != shared.down {
                        shared.active_at = Some(Instant::now());
                    }
                    shared.down = down;
                }
                ctx.request_repaint();
            }
            Some("error") => {
                let text = |key| field(key).and_then(Pack::as_str).map(clean_name).unwrap_or_default();
                log::warn!("OpenAxis: server error {}: {}", text("code"), text("message"));
            }
            _ => {}
        }
    }
}

/// The `hello` this client sends. Every field is text; `target` names this process when its
/// identity is known (`pid`, from [`target_pid`]) and is left out otherwise, as the spec allows.
fn hello(pid: Option<&str>) -> Vec<u8> {
    let mut entries = vec![
        ("type", Pack::str("hello")),
        ("proto", Pack::str(PROTO)),
        ("client_name", Pack::str("SolidCraft")),
        ("client_version", Pack::str(env!("CARGO_PKG_VERSION"))),
    ];
    if let Some(pid) = pid {
        entries.push(("target", Pack::Map(vec![(Pack::str("pid"), Pack::str(pid))])));
    }
    map(&entries)
}

/// This process's OpenAxis identity for `hello.target.pid`.
fn target_pid() -> Option<String> {
    // Linux names the process by its pid namespace too; the link reads `pid:[<inode>]`.
    #[cfg(target_os = "linux")]
    let namespace = Some(std::fs::read_link("/proc/self/ns/pid").ok().and_then(|link| link.to_str().map(str::to_owned)));
    #[cfg(not(target_os = "linux"))]
    let namespace: Option<Option<String>> = None;
    pid_identity(std::process::id(), namespace.as_ref().map(Option::as_deref))
}

/// A process's OpenAxis identity: a decimal string, never a number (servers refuse a number).
/// `namespace` is `None` where processes have no pid namespace (Windows, macOS), giving `"<pid>"`,
/// and on Linux the target of `/proc/self/ns/pid`, giving `"<namespace inode>:<pid>"`. A Linux
/// namespace that can't be read gives no identity: a bare pid there would name the wrong process.
fn pid_identity(pid: u32, namespace: Option<Option<&str>>) -> Option<String> {
    let pid = Some(pid).filter(|pid| *pid > 0)?;
    match namespace {
        None => Some(pid.to_string()),
        Some(link) => {
            let inode = link?.strip_prefix("pid:[")?.strip_suffix(']')?;
            // Digits only, so a sign or space can't slip through the number parse below.
            let inode = Some(inode).filter(|inode| !inode.is_empty() && inode.bytes().all(|b| b.is_ascii_digit()))?;
            let inode = inode.parse::<u64>().ok().filter(|inode| *inode > 0)?;
            Some(format!("{inode}:{pid}"))
        }
    }
}

/// A bitmask with bit N for button N + 1 as a set of button numbers.
fn mask_buttons(mask: u64) -> ButtonSet {
    let mut set = ButtonSet::EMPTY;
    for bit in 0..64_u8 {
        if mask & (1 << bit) != 0 {
            set.insert(bit + 1);
        }
    }
    set
}

/// A name from the server, without control characters and at most [`MAX_NAME`] characters.
fn clean_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect::<String>().trim().to_owned()
}

/// A MessagePack map with string keys, encoded.
fn map(entries: &[(&str, Pack)]) -> Vec<u8> {
    let mut out = Vec::new();
    Pack::Map(entries.iter().map(|(key, value)| (Pack::str(key), value.clone())).collect()).encode(&mut out);
    out
}

/// A MessagePack value: what this client reads and writes. Binary and extension values are read
/// and kept as [`Pack::Other`].
#[derive(Clone, Debug, PartialEq)]
enum Pack {
    Nil,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Str(String),
    Array(Vec<Pack>),
    Map(Vec<(Pack, Pack)>),
    Other,
}

/// How deep arrays and maps may nest in a message.
const MAX_DEPTH: usize = 16;

impl Pack {
    fn str(text: &str) -> Self {
        Self::Str(text.to_owned())
    }

    fn as_str(&self) -> Option<&str> {
        if let Self::Str(text) = self { Some(text) } else { None }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Uint(v) => Some(*v),
            Self::Int(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(v) => Some(*v),
            Self::Uint(v) => Some(*v as f64),
            Self::Int(v) => Some(*v as f64),
            _ => None,
        }
    }

    /// Reads one whole message; anything malformed or left over is an error.
    fn decode(bytes: &[u8]) -> Result<Self, ()> {
        let mut at = 0;
        let value = Self::read(bytes, &mut at, 0)?;
        if at == bytes.len() { Ok(value) } else { Err(()) }
    }

    fn read(bytes: &[u8], at: &mut usize, depth: usize) -> Result<Self, ()> {
        if depth > MAX_DEPTH {
            return Err(());
        }
        let take = |at: &mut usize, n: usize| -> Result<&[u8], ()> {
            let end = at.checked_add(n).ok_or(())?;
            let slice = bytes.get(*at..end).ok_or(())?;
            *at = end;
            Ok(slice)
        };
        let uint = |at: &mut usize, n: usize| -> Result<u64, ()> { Ok(take(at, n)?.iter().fold(0_u64, |v, b| (v << 8) | u64::from(*b))) };
        let len = |at: &mut usize, n: usize| -> Result<usize, ()> { usize::try_from(uint(at, n)?).map_err(|_| ()) };
        let text = |at: &mut usize, n: usize| -> Result<Self, ()> { Ok(Self::Str(std::str::from_utf8(take(at, n)?).map_err(|_| ())?.to_owned())) };
        let tag = *take(at, 1)?.first().ok_or(())?;
        let array = |at: &mut usize, n: usize| -> Result<Self, ()> {
            // Each value takes a byte at least: a count past what is left is a lie.
            if n > bytes.len().saturating_sub(*at) {
                return Err(());
            }
            (0..n).map(|_| Self::read(bytes, at, depth + 1)).collect::<Result<_, _>>().map(Self::Array)
        };
        let pairs = |at: &mut usize, n: usize| -> Result<Self, ()> {
            if n > bytes.len().saturating_sub(*at) / 2 {
                return Err(());
            }
            (0..n).map(|_| Ok((Self::read(bytes, at, depth + 1)?, Self::read(bytes, at, depth + 1)?))).collect::<Result<_, _>>().map(Self::Map)
        };
        let skip = |at: &mut usize, n: usize| -> Result<Self, ()> { take(at, n).map(|_| Self::Other) };
        Ok(match tag {
            0x00..=0x7f => Self::Uint(u64::from(tag)),
            0x80..=0x8f => pairs(at, usize::from(tag & 0x0f))?,
            0x90..=0x9f => array(at, usize::from(tag & 0x0f))?,
            0xa0..=0xbf => text(at, usize::from(tag & 0x1f))?,
            0xc0 => Self::Nil,
            0xc2 => Self::Bool(false),
            0xc3 => Self::Bool(true),
            0xc4 => {
                let n = len(at, 1)?;
                skip(at, n)?
            }
            0xc5 => {
                let n = len(at, 2)?;
                skip(at, n)?
            }
            0xc6 => {
                let n = len(at, 4)?;
                skip(at, n)?
            }
            // Extensions: a length, a type byte and the data.
            0xc7 => {
                let n = len(at, 1)?.saturating_add(1);
                skip(at, n)?
            }
            0xc8 => {
                let n = len(at, 2)?.saturating_add(1);
                skip(at, n)?
            }
            0xc9 => {
                let n = len(at, 4)?.saturating_add(1);
                skip(at, n)?
            }
            0xca => Self::Float(f64::from(f32::from_bits(u32::try_from(uint(at, 4)?).map_err(|_| ())?))),
            0xcb => Self::Float(f64::from_bits(uint(at, 8)?)),
            0xcc => Self::Uint(uint(at, 1)?),
            0xcd => Self::Uint(uint(at, 2)?),
            0xce => Self::Uint(uint(at, 4)?),
            0xcf => Self::Uint(uint(at, 8)?),
            0xd0 => Self::Int(i64::from(uint(at, 1)? as u8 as i8)),
            0xd1 => Self::Int(i64::from(uint(at, 2)? as u16 as i16)),
            0xd2 => Self::Int(i64::from(uint(at, 4)? as u32 as i32)),
            0xd3 => Self::Int(uint(at, 8)? as i64),
            0xd4 => skip(at, 2)?,
            0xd5 => skip(at, 3)?,
            0xd6 => skip(at, 5)?,
            0xd7 => skip(at, 9)?,
            0xd8 => skip(at, 17)?,
            0xd9 => {
                let n = len(at, 1)?;
                text(at, n)?
            }
            0xda => {
                let n = len(at, 2)?;
                text(at, n)?
            }
            0xdb => {
                let n = len(at, 4)?;
                text(at, n)?
            }
            0xdc => {
                let n = len(at, 2)?;
                array(at, n)?
            }
            0xdd => {
                let n = len(at, 4)?;
                array(at, n)?
            }
            0xde => {
                let n = len(at, 2)?;
                pairs(at, n)?
            }
            0xdf => {
                let n = len(at, 4)?;
                pairs(at, n)?
            }
            0xe0..=0xff => Self::Int(i64::from(tag as i8)),
            // 0xc1 is never used.
            _ => return Err(()),
        })
    }

    /// Writes the value. Lengths past `u32` (never made here) are cut to it.
    fn encode(&self, out: &mut Vec<u8>) {
        fn head(out: &mut Vec<u8>, n: usize, fix: u8, fix_max: usize, tags: [u8; 3]) {
            match n {
                n if n <= fix_max => out.push(fix | n as u8),
                n if n <= usize::from(u8::MAX) && tags[0] != 0 => out.extend([tags[0], n as u8]),
                n if n <= usize::from(u16::MAX) => {
                    out.push(tags[1]);
                    out.extend((n as u16).to_be_bytes());
                }
                n => {
                    out.push(tags[2]);
                    out.extend(u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes());
                }
            }
        }
        match self {
            Self::Nil | Self::Other => out.push(0xc0),
            Self::Bool(v) => out.push(if *v { 0xc3 } else { 0xc2 }),
            Self::Uint(v) => match *v {
                v if v < 0x80 => out.push(v as u8),
                v => {
                    out.push(0xcf);
                    out.extend(v.to_be_bytes());
                }
            },
            Self::Int(v) => match *v {
                v if (-32..0).contains(&v) => out.push(v as u8),
                v if v >= 0 => Self::Uint(v as u64).encode(out),
                v => {
                    out.push(0xd3);
                    out.extend(v.to_be_bytes());
                }
            },
            Self::Float(v) => {
                out.push(0xcb);
                out.extend(v.to_bits().to_be_bytes());
            }
            Self::Str(text) => {
                head(out, text.len(), 0xa0, 31, [0xd9, 0xda, 0xdb]);
                out.extend(text.as_bytes());
            }
            Self::Array(values) => {
                head(out, values.len(), 0x90, 15, [0, 0xdc, 0xdd]);
                values.iter().for_each(|v| v.encode(out));
            }
            Self::Map(entries) => {
                head(out, entries.len(), 0x80, 15, [0, 0xde, 0xdf]);
                for (key, value) in entries {
                    key.encode(out);
                    value.encode(out);
                }
            }
        }
    }
}

/// A WebSocket client connection: one MessagePack message per binary message.
struct Socket {
    stream: TcpStream,
    /// Bytes read and not yet made into a frame.
    buffer: Vec<u8>,
    /// A message arriving in several frames, so far.
    partial: Option<(u8, Vec<u8>)>,
    /// Varies the masks of the frames sent.
    mask_seed: u32,
}

/// RFC 6455's nonce in the handshake. A fixed one serves on this computer: it only proves to the
/// server that the client speaks WebSocket, and the answer to it is not checked here.
const HANDSHAKE_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

impl Socket {
    fn open(mut stream: TcpStream, port: u16) -> std::io::Result<Self> {
        stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
        let request = format!(
            "GET / HTTP/1.1\r\nHost: localhost:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {HANDSHAKE_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes())?;
        let mut buffer = Vec::new();
        let end = loop {
            if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                break end + 4;
            }
            if buffer.len() > 8192 {
                return Err(std::io::Error::new(ErrorKind::InvalidData, "handshake answer too long"));
            }
            let mut chunk = [0; 1024];
            let n = stream.read(&mut chunk)?;
            if n == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            buffer.extend(chunk.get(..n).unwrap_or_default());
        };
        let status = buffer.split(|b| *b == b'\n').next().unwrap_or_default();
        if !status.starts_with(b"HTTP/1.1 101") {
            return Err(std::io::Error::new(ErrorKind::InvalidData, "the server didn't switch to WebSocket"));
        }
        buffer.drain(..end);
        stream.set_read_timeout(Some(READ_WAKE))?;
        let mask_seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x5eed, |d| d.subsec_nanos());
        Ok(Self { stream, buffer, partial: None, mask_seed })
    }

    /// Sends one binary message.
    fn send(&mut self, payload: &[u8]) -> std::io::Result<()> {
        self.frame(0x2, payload)
    }

    /// Says goodbye; the connection is dropped after it whatever the answer.
    fn close(&mut self) {
        let _ = self.frame(0x8, &1000_u16.to_be_bytes());
    }

    fn frame(&mut self, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
        // A client masks every frame (RFC 6455 5.3).
        self.mask_seed = self.mask_seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let mask = self.mask_seed.to_be_bytes();
        let mut out = vec![0x80 | opcode];
        match payload.len() {
            n if n < 126 => out.push(0x80 | n as u8),
            n if n <= usize::from(u16::MAX) => {
                out.push(0x80 | 126);
                out.extend((n as u16).to_be_bytes());
            }
            n => {
                out.push(0x80 | 127);
                out.extend((n as u64).to_be_bytes());
            }
        }
        out.extend(mask);
        out.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
        self.stream.write_all(&out)
    }

    /// The next whole binary message, or none when nothing came within [`READ_WAKE`]. Answers
    /// pings; a close, the end of the stream or a broken frame ends the connection (an error).
    fn next(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            if let Some((fin, opcode, payload)) = self.take_frame()? {
                match opcode {
                    0x0 => {
                        let Some((_, so_far)) = &mut self.partial else { return Err(broken("a continuation without a start")) };
                        so_far.extend(payload);
                        if so_far.len() > MAX_MESSAGE {
                            return Err(broken("message too long"));
                        }
                        if fin && let Some((0x2, whole)) = self.partial.take() {
                            return Ok(Some(whole));
                        }
                    }
                    0x1 | 0x2 if fin => {
                        self.partial = None;
                        if opcode == 0x2 {
                            return Ok(Some(payload));
                        }
                    }
                    0x1 | 0x2 => self.partial = Some((opcode, payload)),
                    0x8 => {
                        self.close();
                        return Err(ErrorKind::ConnectionAborted.into());
                    }
                    0x9 => self.frame(0xa, &payload)?,
                    0xa => {}
                    _ => return Err(broken("unknown opcode")),
                }
                continue;
            }
            let mut chunk = [0; 4096];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.buffer.extend(chunk.get(..n).unwrap_or_default()),
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(None),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// One whole frame from the buffer: (fin, opcode, unmasked payload), or none until more comes.
    fn take_frame(&mut self) -> std::io::Result<Option<(bool, u8, Vec<u8>)>> {
        let b = &self.buffer;
        let (Some(&first), Some(&second)) = (b.first(), b.get(1)) else { return Ok(None) };
        let (fin, opcode, masked) = (first & 0x80 != 0, first & 0x0f, second & 0x80 != 0);
        let (len, mut at) = match second & 0x7f {
            126 => match b.get(2..4).and_then(|n| <[u8; 2]>::try_from(n).ok()) {
                Some(n) => (u64::from(u16::from_be_bytes(n)), 4),
                None => return Ok(None),
            },
            127 => match b.get(2..10).and_then(|n| <[u8; 8]>::try_from(n).ok()) {
                Some(n) => (u64::from_be_bytes(n), 10),
                None => return Ok(None),
            },
            n => (u64::from(n), 2),
        };
        let len = usize::try_from(len).ok().filter(|len| *len <= MAX_MESSAGE).ok_or_else(|| broken("frame too long"))?;
        let mask = if masked {
            let Some(mask) = b.get(at..at + 4).and_then(|m| <[u8; 4]>::try_from(m).ok()) else { return Ok(None) };
            at += 4;
            Some(mask)
        } else {
            None
        };
        let Some(payload) = b.get(at..at + len) else { return Ok(None) };
        let payload = match mask {
            Some(mask) => payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m).collect(),
            None => payload.to_vec(),
        };
        self.buffer.drain(..at + len);
        Ok(Some((fin, opcode, payload)))
    }
}

fn broken(what: &'static str) -> std::io::Error {
    std::io::Error::new(ErrorKind::InvalidData, what)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ui_egui::prefs::SpaceMouseMotion;
    use solidcraft_ui_egui::space_mouse::{DriverMapping, navigate_frame, share_axes};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// A fake OpenAxis server's side of one connection: the handshake, then messages either way.
    struct Peer {
        stream: TcpStream,
        buffer: Vec<u8>,
    }

    impl Peer {
        fn accept(listener: &TcpListener) -> Self {
            let mut stream = accept_within(listener);
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET / HTTP/1.1\r\n") && request.contains("Upgrade: websocket\r\n"), "{request}");
            assert!(request.contains("Sec-WebSocket-Version: 13\r\n"));
            stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").unwrap();
            Self { stream, buffer: Vec::new() }
        }

        /// Sends a binary message, unmasked as a server does, split in two frames when asked.
        fn send(&mut self, message: &[u8], split: bool) {
            let mut out = Vec::new();
            let mut frame = |opcode: u8, fin: bool, payload: &[u8]| {
                out.push(if fin { 0x80 } else { 0 } | opcode);
                if payload.len() < 126 {
                    out.push(payload.len() as u8);
                } else {
                    out.push(126);
                    out.extend((payload.len() as u16).to_be_bytes());
                }
                out.extend(payload);
            };
            if split {
                let (a, b) = message.split_at(message.len() / 2);
                frame(0x2, false, a);
                frame(0x9, true, b"hi");
                frame(0x0, true, b);
            } else {
                frame(0x2, true, message);
            }
            self.stream.write_all(&out).unwrap();
        }

        /// The next frame the client sent, unmasked: (opcode, payload).
        fn frame(&mut self) -> (u8, Vec<u8>) {
            loop {
                let mut socket =
                    Socket { stream: self.stream.try_clone().unwrap(), buffer: std::mem::take(&mut self.buffer), partial: None, mask_seed: 0 };
                let taken = socket.take_frame().unwrap();
                self.buffer = socket.buffer;
                if let Some((fin, opcode, payload)) = taken {
                    assert!(fin);
                    return (opcode, payload);
                }
                let mut chunk = [0; 1024];
                let n = self.stream.read(&mut chunk).unwrap();
                assert!(n > 0, "the client hung up");
                self.buffer.extend(&chunk[..n]);
            }
        }

        /// The client's first message, checked as Rotatrix's server checks a hello. A hello it
        /// would refuse gets the server's `bad_request` error and fails the test.
        fn hello(&mut self) -> Vec<(Pack, Pack)> {
            let (opcode, payload) = self.frame();
            assert_eq!(opcode, 0x2, "the first message is binary");
            let Pack::Map(message) = Pack::decode(&payload).unwrap() else { panic!("not a map") };
            if let Err(complaint) = check_hello(&message) {
                let error = map(&[("type", Pack::str("error")), ("code", Pack::str("bad_request")), ("message", Pack::str(&complaint))]);
                self.send(&error, false);
                panic!("Malformed hello message: {complaint}");
            }
            message
        }

        /// Nothing comes from the client for `quiet`: it waits for the hello to be accepted.
        fn silent_for(&mut self, quiet: Duration) {
            assert!(self.buffer.is_empty(), "the client sent before the hello was accepted");
            self.stream.set_read_timeout(Some(quiet)).unwrap();
            let mut byte = [0];
            match self.stream.read(&mut byte) {
                Err(error) => assert!(matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut), "{error}"),
                Ok(n) => panic!("the client sent {n} byte(s) before the hello was accepted"),
            }
            self.stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        }

        /// The next message of `kind` from the client, skipping the others (heartbeats, focus).
        fn expect(&mut self, kind: &str) -> Vec<(Pack, Pack)> {
            // Heartbeats keep coming, so a missed message would otherwise be waited for forever.
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert!(Instant::now() < deadline, "timed out waiting for the client's {kind}");
                let (opcode, payload) = self.frame();
                if opcode != 0x2 {
                    continue;
                }
                let Pack::Map(message) = Pack::decode(&payload).unwrap() else { panic!("not a map") };
                if message.iter().any(|(k, v)| k.as_str() == Some("type") && v.as_str() == Some(kind)) {
                    return message;
                }
            }
        }
    }

    /// What Rotatrix's server requires of a hello before it answers: `type` "hello", the other
    /// fields text, and `target` (when sent) a map with `pid` or `app`, its `pid` a canonical PID
    /// string (`^[1-9][0-9]*(?::[1-9][0-9]*)?$`; a number is refused). The complaint is its log's.
    fn check_hello(message: &[(Pack, Pack)]) -> Result<(), String> {
        let canonical = |part: &str| part.bytes().next().is_some_and(|b| (b'1'..=b'9').contains(&b)) && part.bytes().all(|b| b.is_ascii_digit());
        let field = |key: &str| message.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v);
        if field("type").and_then(Pack::as_str) != Some("hello") {
            return Err("hello.type must be \"hello\"".into());
        }
        for key in ["proto", "client_name", "client_version"] {
            if field(key).is_some_and(|v| v.as_str().is_none()) {
                return Err(format!("hello.{key} must be a string"));
            }
        }
        let Some(target) = field("target") else { return Ok(()) };
        let Pack::Map(target) = target else { return Err("hello.target must be a map".into()) };
        let inner = |key: &str| target.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v);
        let (pid, app) = (inner("pid"), inner("app"));
        if pid.is_none() && app.is_none() {
            return Err("hello.target must include pid or app".into());
        }
        if let Some(pid) = pid {
            let ok = pid.as_str().is_some_and(|pid| {
                let mut parts = pid.split(':');
                parts.clone().count() <= 2 && parts.all(canonical)
            });
            if !ok {
                return Err("hello.target.pid must be a canonical positive PID string".into());
            }
        }
        if app.is_some_and(|app| app.as_str().is_none_or(str::is_empty)) {
            return Err("hello.target.app must be a non-empty string".into());
        }
        Ok(())
    }

    /// The client's next connection, failing the test after 5 s instead of waiting forever.
    fn accept_within(listener: &TcpListener) -> TcpStream {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "timed out waiting for the client to connect");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream
    }

    fn get<'a>(message: &'a [(Pack, Pack)], key: &str) -> &'a Pack {
        &message.iter().find(|(k, _)| k.as_str() == Some(key)).unwrap().1
    }

    fn wait_for(what: &str, mut check: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !check() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn frame_message(seq: u64, t_us: u64, values: [f64; 6]) -> Vec<u8> {
        map(&[
            ("type", Pack::str("frame")),
            ("seq", Pack::Uint(seq)),
            ("t_us", Pack::Uint(t_us)),
            ("values", Pack::Array(values.iter().map(|v| Pack::Float(*v)).collect())),
        ])
    }

    /// A focused app with a document open and the device-app setting on.
    fn focused_app() -> (SolveApp, Context) {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        app.preferences.nav_bridge_enabled = true;
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
        (app, ctx)
    }

    #[test]
    fn messagepack_reads_back_what_it_writes_and_refuses_broken_input() {
        let value = Pack::Map(vec![
            (Pack::str("type"), Pack::str("frame")),
            (
                Pack::str("n"),
                Pack::Array(vec![Pack::Uint(5), Pack::Uint(300), Pack::Int(-3), Pack::Int(-300), Pack::Float(0.25), Pack::Nil, Pack::Bool(true)]),
            ),
            (Pack::str("long"), Pack::str(&"x".repeat(300))),
        ]);
        let mut bytes = Vec::new();
        value.encode(&mut bytes);
        assert_eq!(Pack::decode(&bytes), Ok(value));
        // Forms other writers use: float32, int8, str8, map16, array16, bin and ext are read too.
        assert_eq!(Pack::decode(&[0xca, 0x3f, 0x80, 0, 0]), Ok(Pack::Float(1.0)));
        assert_eq!(Pack::decode(&[0xd0, 0xff]), Ok(Pack::Int(-1)));
        assert_eq!(Pack::decode(&[0xd9, 1, b'a']), Ok(Pack::str("a")));
        assert_eq!(Pack::decode(&[0xde, 0, 1, 0xa1, b'k', 0x01]), Ok(Pack::Map(vec![(Pack::str("k"), Pack::Uint(1))])));
        assert_eq!(Pack::decode(&[0xdc, 0, 1, 0xc0]), Ok(Pack::Array(vec![Pack::Nil])));
        assert_eq!(Pack::decode(&[0xc4, 2, 1, 2]), Ok(Pack::Other));
        assert_eq!(Pack::decode(&[0xd4, 1, 2]), Ok(Pack::Other));
        // Truncated, lying about counts, unused tags, nested too deep, trailing bytes, bad UTF-8.
        for bad in [
            &[0xcb, 0, 0][..],
            &[0xdd, 0xff, 0xff, 0xff, 0xff],
            &[0xdf, 0xff, 0xff, 0xff, 0xff],
            &[0xc1],
            &[0x91; 40],
            &[0x01, 0x02],
            &[0xa1, 0xff],
            &[],
        ] {
            assert!(Pack::decode(bad).is_err(), "{bad:?}");
        }
    }

    /// The hello Rotatrix accepts (#29004): every field text, the pid a decimal string.
    #[test]
    fn the_hello_is_all_text_with_the_pid_as_a_decimal_string() {
        let Ok(Pack::Map(sent)) = Pack::decode(&hello(Some("4639"))) else { panic!("not a map") };
        let keys: Vec<_> = sent.iter().map(|(k, _)| k.as_str().unwrap()).collect();
        assert_eq!(keys, ["type", "proto", "client_name", "client_version", "target"]);
        assert_eq!(get(&sent, "type"), &Pack::str("hello"));
        assert_eq!(get(&sent, "proto"), &Pack::str("openaxis/1.0"));
        assert_eq!(get(&sent, "client_name"), &Pack::str("SolidCraft"));
        assert_eq!(get(&sent, "client_version"), &Pack::str(env!("CARGO_PKG_VERSION")));
        assert_eq!(get(&sent, "target"), &Pack::Map(vec![(Pack::str("pid"), Pack::str("4639"))]));
        assert_eq!(check_hello(&sent), Ok(()));
        // The wire bytes: the pid goes out as a MessagePack str (0xa4 "4639"), not an integer.
        let mut target = Vec::new();
        Pack::Map(vec![(Pack::str("pid"), Pack::str("4639"))]).encode(&mut target);
        assert_eq!(target, [0x81, 0xa3, b'p', b'i', b'd', 0xa4, b'4', b'6', b'3', b'9']);
        // Without an identity the target is left out, which the spec allows.
        let Ok(Pack::Map(bare)) = Pack::decode(&hello(None)) else { panic!("not a map") };
        assert!(bare.iter().all(|(k, _)| k.as_str() != Some("target")));
        assert_eq!(check_hello(&bare), Ok(()));
        // This process's own hello passes the server's check.
        let Ok(Pack::Map(own)) = Pack::decode(&hello(target_pid().as_deref())) else { panic!("not a map") };
        assert_eq!(check_hello(&own), Ok(()));
        // The 0.58.3 hello, with the pid as a number, is refused as Rotatrix refuses it.
        let numeric = vec![(Pack::str("type"), Pack::str("hello")), (Pack::str("target"), Pack::Map(vec![(Pack::str("pid"), Pack::Uint(4639))]))];
        assert_eq!(check_hello(&numeric), Err("hello.target.pid must be a canonical positive PID string".into()));
        for bad in ["", "0", "04639", "+4639", " 4639", "4639:", ":4639", "1:2:3", "1:0"] {
            let message = vec![(Pack::str("type"), Pack::str("hello")), (Pack::str("target"), Pack::Map(vec![(Pack::str("pid"), Pack::str(bad))]))];
            assert!(check_hello(&message).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_pid_identity_is_the_pid_or_on_linux_the_namespace_and_the_pid() {
        // Windows and macOS: the pid alone.
        assert_eq!(pid_identity(4639, None).as_deref(), Some("4639"));
        // Linux: the pid namespace's inode, then the pid.
        assert_eq!(pid_identity(4639, Some(Some("pid:[4026531836]"))).as_deref(), Some("4026531836:4639"));
        // A namespace that can't be read or doesn't parse gives no identity, never a bare pid.
        for link in [None, Some("pid:[]"), Some("pid:[0]"), Some("pid:[+5]"), Some("net:[4026531836]"), Some("pid:[12x]")] {
            assert_eq!(pid_identity(4639, Some(link)), None, "{link:?}");
        }
        assert_eq!(pid_identity(0, None), None);
        #[cfg(target_os = "linux")]
        assert!(target_pid().is_some_and(|pid| pid.ends_with(&format!(":{}", std::process::id()))));
        #[cfg(not(target_os = "linux"))]
        assert_eq!(target_pid(), Some(std::process::id().to_string()));
    }

    #[test]
    fn button_bits_are_button_numbers_from_one() {
        assert_eq!(mask_buttons(0b101), {
            let mut set = ButtonSet::of(1);
            set.insert(3);
            set
        });
        assert!(mask_buttons(1 << 63).contains(64));
        assert_eq!(mask_buttons(0), ButtonSet::EMPTY);
    }

    /// The ball's turn reaches the view exactly as a 3D mouse's reading of the same shares on HID
    /// does, in both motion models and with an axis inverted and per-axis speed set.
    #[test]
    fn the_balls_turn_moves_the_view_as_the_same_reading_from_a_3d_mouse() {
        let rates = [1.0, -0.5, 0.2, 0.8, -0.6, 0.4];
        for model in [SpaceMouseMotion::Object, SpaceMouseMotion::TargetCamera] {
            for reverse in [[false; 6], [false, true, false, false, false, true]] {
                let mut client = OpenAxis::inactive();
                let (mut app, ctx) = focused_app();
                let (mut hid, _) = focused_app();
                for app in [&mut app, &mut hid] {
                    app.preferences.space_mouse_motion = model;
                    app.preferences.space_mouse_reverse = reverse;
                    app.preferences.space_mouse_axis_speed = [1.0, 2.0, 1.0, 0.5, 1.0, 1.0];
                }
                let start = Instant::now();
                client.tick_at(&mut app, &ctx, start);
                {
                    let mut shared = client.shared.lock().unwrap();
                    shared.server = Some("Rotatrix".into());
                    // 16 ms of the ball at these rates, in two frames of 8 ms.
                    shared.turned = rates.map(|r| r * 0.016);
                    shared.arrived = true;
                    shared.active_at = Some(start);
                }
                let now = start + Duration::from_millis(16);
                client.tick_at(&mut app, &ctx, now);
                assert_eq!(app.space_mouse.bridge.as_deref(), Some("Rotatrix"), "Preferences names the server");
                assert_eq!(app.space_mouse.device.as_deref(), Some("openaxis Rotatrix"));
                hid.space_mouse.device = Some("hid 046d:c62b".into());
                navigate_frame(&mut hid, &ctx, DriverMapping::object_mode(), share_axes(rates.map(|r| r / FULL_RATE)), 0.016);
                let handed = app.space_mouse.motion.expect("the turn reached the view");
                let expected = hid.space_mouse.motion.expect("the cap's motion reached the view");
                assert_eq!(handed.motion, expected.motion, "{model:?} {reverse:?}");
                assert!((handed.seconds - expected.seconds).abs() < 1e-9);
                assert_eq!(app.viewport.device_motion, Some(handed));
                // Rested past the active time, the ball is no longer the 3D mouse read.
                client.tick_at(&mut app, &ctx, now + ACTIVE_FOR);
                assert_eq!(app.space_mouse.device, None);
                assert_eq!(client.shared.lock().unwrap().reading(now + ACTIVE_FOR), None);
            }
        }
    }

    #[test]
    fn nothing_moves_with_the_setting_off_or_in_a_window_without_focus() {
        for (enabled, focused) in [(false, true), (true, false)] {
            let mut client = OpenAxis::inactive();
            let (mut app, ctx) = focused_app();
            app.preferences.nav_bridge_enabled = enabled;
            ctx.run_ui(egui::RawInput { focused, ..Default::default() }, |_| {}).textures_delta.clear();
            let start = Instant::now();
            client.tick_at(&mut app, &ctx, start);
            {
                let mut shared = client.shared.lock().unwrap();
                shared.server = Some("Rotatrix".into());
                shared.turned = [0.05; 6];
                shared.active_at = Some(start);
            }
            client.tick_at(&mut app, &ctx, start + Duration::from_millis(16));
            assert_eq!(app.space_mouse.motion, None, "enabled {enabled} focused {focused}");
            assert_eq!(client.shared.lock().unwrap().focused, focused, "the reader learns the focus");
            assert_eq!(client.buttons().is_some(), enabled);
        }
    }

    /// Against a fake server on loopback: hello, subscribe, focus and heartbeat go out; axes in the
    /// server's order, frames (also split over two WebSocket frames, with a ping between) and
    /// buttons come in; a dropped connection is retried, and dropping the client ends its thread.
    #[test]
    fn talks_to_a_server_reads_its_stream_and_connects_again_after_a_drop() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let ctx = Context::default();
        let client = OpenAxis::start_on(&ctx, port);
        {
            let mut shared = client.shared.lock().unwrap();
            shared.wanted = true;
            shared.focused = true;
        }
        let mut peer = Peer::accept(&listener);
        let hello = peer.hello();
        assert_eq!(get(&hello, "proto").as_str(), Some(PROTO));
        assert_eq!(get(&hello, "client_name").as_str(), Some("SolidCraft"));
        let Pack::Map(target) = get(&hello, "target") else { panic!("no target") };
        assert_eq!(get(target, "pid").as_str(), target_pid().as_deref());
        // Nothing else (focus, heartbeats) goes out until the server accepts the hello.
        peer.silent_for(Duration::from_millis(300));
        peer.send(&map(&[("type", Pack::str("hello_ack")), ("proto", Pack::str(PROTO)), ("server_name", Pack::str("Rotatrix\u{7}"))]), false);
        let subscribe = peer.expect("subscribe");
        assert_eq!(get(&subscribe, "axes"), &Pack::Array(AXES.iter().map(|a| Pack::str(a)).collect()));
        assert_eq!(get(&peer.expect("focus"), "focused"), &Pack::Bool(true));
        wait_for("the server's name", || client.shared.lock().unwrap().server.as_deref() == Some("Rotatrix"));
        // The server's order: rotations first, and an axis this version doesn't know.
        let order = ["rx", "ry", "rz", "dial", "tx", "ty", "tz"];
        peer.send(&map(&[("type", Pack::str("axes")), ("axes", Pack::Array(order.iter().map(|a| Pack::str(a)).collect()))]), false);
        let values = |rates: [f64; 7]| {
            map(&[
                ("type", Pack::str("frame")),
                ("seq", Pack::Uint(1)),
                ("t_us", Pack::Uint(0)),
                ("values", Pack::Array(rates.map(Pack::Float).into())),
            ])
        };
        // The first frame stands for at most MAX_FRAME_GAP; the next for the time between them.
        peer.send(&values([1.0, 2.0, 3.0, 99.0, 4.0, 5.0, 6.0]), false);
        let second = map(&[
            ("type", Pack::str("frame")),
            ("seq", Pack::Uint(2)),
            ("t_us", Pack::Uint(10_000)),
            ("values", Pack::Array([1.0, 2.0, 3.0, 99.0, 4.0, 5.0, 6.0].map(Pack::Float).into())),
        ]);
        peer.send(&second, true);
        assert_eq!(peer.frame(), (0xa, b"hi".to_vec()), "a ping is answered");
        wait_for("both frames", || client.shared.lock().unwrap().turned[0] > 4.0 * (MAX_FRAME_GAP + 0.01) - 1e-9);
        let turned = client.shared.lock().unwrap().turned;
        let expected = [4.0, 5.0, 6.0, 1.0, 2.0, 3.0].map(|rate| rate * (MAX_FRAME_GAP + 0.01));
        for (got, want) in turned.iter().zip(expected) {
            assert!((got - want).abs() < 1e-12, "{turned:?} {expected:?}");
        }
        // Buttons: 1 and 3 down, then 3 up and 2 down.
        peer.send(&map(&[("type", Pack::str("buttons")), ("buttons", Pack::Uint(0b101))]), false);
        peer.send(&map(&[("type", Pack::str("buttons")), ("buttons", Pack::Uint(0b011))]), false);
        wait_for("the buttons", || client.shared.lock().unwrap().down == mask_buttons(0b011));
        let seen = client.buttons().expect("the ball is the 3D mouse read");
        assert_eq!(seen.device.as_deref(), Some("openaxis Rotatrix"));
        assert_eq!(seen.taps, mask_buttons(0b111), "each press is kept until the frame takes it");
        assert_eq!(client.buttons().map(|b| b.taps), Some(ButtonSet::EMPTY), "a tap is taken once");
        let generation = seen.generation;
        // Focus goes out when it changes; a heartbeat comes every second.
        client.shared.lock().unwrap().focused = false;
        assert_eq!(get(&peer.expect("focus"), "focused"), &Pack::Bool(false));
        peer.expect("heartbeat");
        // Junk is skipped, not fatal: a text message, a non-map and an unknown type.
        peer.stream.write_all(&[0x81, 2, b'h', b'i']).unwrap();
        peer.send(&[0x01], false);
        peer.send(&map(&[("type", Pack::str("motion_start")), ("gesture_id", Pack::Uint(1))]), false);
        peer.send(&frame_message(3, 20_000, [0.0; 6]), false);
        // The server goes away: the client forgets it and connects again.
        drop(peer);
        wait_for("the drop", || client.shared.lock().unwrap().server.is_none());
        let mut peer = Peer::accept(&listener);
        peer.hello();
        peer.send(&map(&[("type", Pack::str("hello_ack")), ("server_name", Pack::str(""))]), false);
        wait_for("the new connection", || client.shared.lock().unwrap().server.as_deref() == Some("OpenAxis"));
        assert_ne!(client.shared.lock().unwrap().generation, generation, "a reconnect is a new connection");
        // A broken frame (too long) ends the connection; the client comes back again.
        peer.stream.write_all(&[0x82, 127, 0xff, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        let mut peer = Peer::accept(&listener);
        // Switching the setting off closes the connection.
        client.shared.lock().unwrap().wanted = false;
        loop {
            let (opcode, _) = peer.frame();
            if opcode == 0x8 {
                break;
            }
        }
        // Dropping the client stops and joins its thread.
        let (done_tx, done) = mpsc::channel();
        std::thread::spawn(move || {
            drop(client);
            let _ = done_tx.send(());
        });
        done.recv_timeout(Duration::from_secs(5)).expect("the reader thread ended");
    }

    #[test]
    fn a_server_that_isnt_websocket_or_isnt_there_is_retried_quietly() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let ctx = Context::default();
        let client = OpenAxis::start_on(&ctx, port);
        client.shared.lock().unwrap().wanted = true;
        for _ in 0..2 {
            let mut stream = accept_within(&listener);
            let mut request = [0; 512];
            let _ = stream.read(&mut request).unwrap();
            stream.write_all(b"HTTP/1.1 404 Not Found\r\n\r\n").unwrap();
        }
        assert!(client.shared.lock().unwrap().server.is_none());
        drop(listener);
        std::thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        drop(client);
        assert!(started.elapsed() < Duration::from_secs(2), "stopping doesn't wait out the retry");
    }

    #[test]
    fn shares_are_the_mean_rate_against_full_deflection() {
        assert_eq!(shares([0.032, -0.016, 0.0, 0.0, 0.0, 0.0], 0.016), [1.0, -0.5, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(shares([1.0; 6], 0.0), [0.0; 6], "no time is rest");
    }
}
