//! The navigation bridge: a 3D input device's own program (a homemade device's driver app) moves
//! the view over a loopback connection, the way a 3D mouse driver hands its axes to the programs
//! it supports, so the device emulates no mouse and the pointer stays the user's.
//!
//! The device app listens on `127.0.0.1:<port>`; with Preferences › Navigation › "Navigate with a
//! device app" on (off by default), SolidCraft connects to it, says hello and reads one JSON
//! object per line (docs/3d-mouse.md). The reader thread only sums the motion; the egui thread
//! hands it to the view once per frame (`space_mouse::bridge_frame`). A device the app says it
//! reads is left to it by the 3D mouse reader ([`Claim`]), so the view doesn't move twice.
//!
//! A device app may also send a 3D mouse's own input, `motion` (the cap's six axes) and `button`
//! (its keys). From the first of them on a connection, the app's device is the 3D mouse read: its
//! motion goes through `space_mouse::navigate_frame` and its keys through `buttons_hook`, as a 3D
//! mouse's do, so every 3D mouse preference applies to it.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use egui::Context;
use serde_json::{Value, json};
use solidcraft_ui_egui::SolveApp;
use solidcraft_ui_egui::space_mouse::{BRIDGE_VIEWS, BridgeMotion, ButtonSet, Buttons, bridge_device, bridge_frame, bridge_step, cap_shares_frame};

/// The longest line read; a longer one is skipped to its end.
const MAX_LINE: usize = 4096;
/// Standard views waiting for the next frame; past this many, more are a flood and dropped.
const MAX_VIEWS: usize = 8;
/// The longest name a device app may give for itself or its device, in characters.
const MAX_NAME: usize = 64;
/// How long a connection attempt waits.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
/// How long a read waits for data before the reader looks at the preferences again.
const READ_WAKE: Duration = Duration::from_millis(250);
/// The wait before connecting again when no device app answered or one went away.
const RETRY_AFTER: Duration = Duration::from_secs(1);
/// In zoom mode, a motion of this many points along Y is one zoom step: with 8 % a step, the 1 %
/// a point that a zoom drag moves.
const POINTS_PER_ZOOM_STEP: f64 = 8.0;
/// How long a device app's last `motion` holds. Past this with nothing new it reads as rest, so an
/// app that stops sending without a `rest` doesn't keep the view turning.
const MOTION_HOLD: Duration = Duration::from_millis(500);
/// The six axes of a `motion` message, in the order of a 3D mouse's reading.
const MOTION_AXES: [&str; 6] = ["tx", "ty", "tz", "rx", "ry", "rz"];

/// A device app's 3D mouse, from the first `motion` or `button` it sent on this connection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Cap {
    /// The last `motion`, as shares of full deflection; zeros at rest.
    shares: [f64; 6],
    /// When it came; none before the first.
    at: Option<Instant>,
    /// Whether a `motion` or `rest` came since the egui thread last looked.
    arrived: bool,
    /// The keys down, by number from 1.
    down: ButtonSet,
    /// The keys pressed since the egui thread last looked, even when let go again before it.
    taps: ButtonSet,
}

/// What the device's motion drives, as the device app last said (`mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Orbit,
    Pan,
    Zoom,
}

/// What the reader thread and the egui thread share.
#[derive(Debug, Default)]
struct Shared {
    /// The port the preferences ask to connect to; none while the bridge is off.
    wanted: Option<u16>,
    /// The device app connected, by the name it gave ("?" until it gives one).
    connected: Option<String>,
    /// The device the connected app reads, as it named it: the 3D mouse reader leaves that one alone.
    device: Option<String>,
    /// Motion since the egui thread last took it.
    motion: BridgeMotion,
    /// Standard views asked for since then.
    views: Vec<String>,
    /// The app's 3D mouse, once it sent `motion` or `button`.
    cap: Option<Cap>,
    /// Counts connections, so keys held across a reconnect are not pressed again.
    generation: u32,
}

impl Shared {
    /// The 3D mouse key the connected app's device is read and saved under, while it sends a 3D
    /// mouse's input and the bridge is wanted.
    fn cap_device(&self) -> Option<String> {
        self.cap?;
        self.wanted?;
        let name = self.device.clone().or_else(|| self.connected.clone())?;
        Some(bridge_device(&name))
    }
}

fn lock(shared: &Mutex<Shared>) -> Option<MutexGuard<'_, Shared>> {
    shared.lock().ok()
}

/// A name a device app gave, without control characters and cut to [`MAX_NAME`]; none when empty.
fn name(value: Option<&Value>) -> Option<String> {
    let name: String = value?.as_str()?.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// A number of a message, finite and in range; none when it isn't one.
fn number(msg: &Value, key: &str) -> f64 {
    bridge_step(msg.get(key).and_then(Value::as_f64).unwrap_or(0.0))
}

/// Takes one line from the device app into `shared`. Lines that aren't a message this version
/// knows are ignored. Returns whether the view has something new to show.
fn consume(line: &[u8], mode: &mut Mode, shared: &mut Shared) -> bool {
    consume_at(line, mode, shared, Instant::now())
}

/// [`consume`], for a line that came at `now`.
fn consume_at(line: &[u8], mode: &mut Mode, shared: &mut Shared, now: Instant) -> bool {
    let Ok(msg) = serde_json::from_slice::<Value>(line) else { return false };
    let add = |shared: &mut Shared, motion: BridgeMotion| {
        shared.motion = shared.motion.plus(motion);
        !motion.is_still()
    };
    match msg.get("t").and_then(Value::as_str) {
        Some("axis") => {
            let (x, y) = (number(&msg, "x"), number(&msg, "y"));
            let motion = match mode {
                Mode::Orbit => BridgeMotion { orbit: [x, y], ..Default::default() },
                Mode::Pan => BridgeMotion { pan: [x, y], ..Default::default() },
                // Up zooms in, as a zoom drag does.
                Mode::Zoom => BridgeMotion { zoom: -y / POINTS_PER_ZOOM_STEP, ..Default::default() },
            };
            add(shared, motion)
        }
        Some("zoom") => add(shared, BridgeMotion { zoom: number(&msg, "d"), ..Default::default() }),
        Some("roll") => add(shared, BridgeMotion { roll: number(&msg, "d"), ..Default::default() }),
        Some("mode") => {
            let on = msg.get("on").and_then(Value::as_bool).unwrap_or(false);
            *mode = match msg.get("mode").and_then(Value::as_str) {
                Some("pan") if on => Mode::Pan,
                Some("zoom") if on => Mode::Zoom,
                _ => Mode::Orbit,
            };
            false
        }
        Some("view") => {
            let view = msg.get("name").and_then(Value::as_str).and_then(|n| BRIDGE_VIEWS.iter().find(|v| **v == n));
            match view {
                Some(view) if shared.views.len() < MAX_VIEWS => {
                    shared.views.push((*view).to_string());
                    true
                }
                _ => false,
            }
        }
        Some(kind @ ("motion" | "rest")) => {
            let cap = shared.cap.get_or_insert_default();
            cap.shares = if kind == "motion" { MOTION_AXES.map(|axis| number(&msg, axis)) } else { [0.0; 6] };
            cap.at = Some(now);
            cap.arrived = true;
            true
        }
        Some("button") => {
            let Some(key) = msg.get("key").and_then(Value::as_u64).and_then(|key| u8::try_from(key).ok()).filter(|key| *key != 0) else {
                return false;
            };
            let cap = shared.cap.get_or_insert_default();
            if msg.get("down").and_then(Value::as_bool).unwrap_or(false) {
                cap.down.insert(key);
                cap.taps.insert(key);
            } else {
                cap.down.remove(key);
            }
            true
        }
        Some("hello") => {
            shared.connected = name(msg.get("server")).or_else(|| shared.connected.clone());
            shared.device = name(msg.get("device"));
            true
        }
        _ => false,
    }
}

/// Splits what arrives into lines, across reads. A line longer than [`MAX_LINE`] is dropped up to
/// its newline, so a peer that never sends one can't make the reader hold more than that.
#[derive(Default)]
struct Lines {
    line: Vec<u8>,
    skipping: bool,
}

impl Lines {
    fn feed(&mut self, mut data: &[u8], mut each: impl FnMut(&[u8])) {
        while !data.is_empty() {
            let end = data.iter().position(|b| *b == b'\n');
            let (part, rest) = match end {
                Some(i) => (data.get(..i).unwrap_or_default(), data.get(i + 1..).unwrap_or_default()),
                None => (data, &[][..]),
            };
            if !self.skipping {
                let room = (MAX_LINE + 1).saturating_sub(self.line.len());
                self.line.extend_from_slice(part.get(..room.min(part.len())).unwrap_or_default());
                if self.line.len() > MAX_LINE {
                    self.line.clear();
                    self.skipping = true;
                }
            }
            if end.is_some() {
                if !self.skipping {
                    each(self.line.strip_suffix(b"\r").unwrap_or(&self.line));
                }
                self.line.clear();
                self.skipping = false;
            }
            data = rest;
        }
    }
}

/// What SolidCraft says first, so the device app knows which program it is driving.
fn hello() -> Value {
    json!({"t": "hello", "app": "solidcraft", "version": env!("CARGO_PKG_VERSION")})
}

/// Reads one connection until the device app closes it, it fails, or the preferences no longer
/// ask for this port; then forgets what it had.
fn serve(mut stream: TcpStream, port: u16, ctx: &Context, shared: &Mutex<Shared>) {
    // Without a read timeout the reader couldn't notice the bridge being switched off.
    if stream.set_read_timeout(Some(READ_WAKE)).is_err() || writeln!(stream, "{}", hello()).is_err() {
        return;
    }
    let _ = stream.set_nodelay(true);
    log::info!("navigation bridge: connected to 127.0.0.1:{port}");
    if let Some(mut shared) = lock(shared) {
        shared.connected = Some("?".into());
        shared.generation = shared.generation.wrapping_add(1);
    }
    ctx.request_repaint();
    let (mut lines, mut mode) = (Lines::default(), Mode::default());
    let mut chunk = [0_u8; 4096];
    while lock(shared).is_some_and(|shared| shared.wanted == Some(port)) {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) => {
                let mut news = false;
                if let Some(mut shared) = lock(shared) {
                    lines.feed(chunk.get(..size).unwrap_or_default(), |line| news |= consume(line, &mut mode, &mut shared));
                }
                if news {
                    ctx.request_repaint();
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(error) => {
                log::info!("navigation bridge: connection lost: {error}");
                break;
            }
        }
    }
    if let Some(mut shared) = lock(shared) {
        *shared = Shared { wanted: shared.wanted, generation: shared.generation, ..Shared::default() };
    }
    ctx.request_repaint();
}

/// Connects to the device app while the preferences ask for it, again whenever it goes away.
fn reader(ctx: Context, shared: Arc<Mutex<Shared>>) {
    loop {
        let Some(port) = lock(&shared).and_then(|shared| shared.wanted) else {
            std::thread::sleep(READ_WAKE);
            continue;
        };
        if let Ok(stream) = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), CONNECT_TIMEOUT) {
            serve(stream, port, &ctx, &shared);
        }
        std::thread::sleep(RETRY_AFTER);
    }
}

/// Which 3D mouse the connected device app reads, for the 3D mouse reader to leave alone. Only
/// the Windows and macOS readers know a device's strings to compare.
#[derive(Clone)]
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub struct Claim(Arc<Mutex<Shared>>);

#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
impl Claim {
    /// Whether a device with these manufacturer and product strings is the one the connected
    /// device app reads (its name appears in one, ignoring case).
    pub fn claims(&self, strings: &[String]) -> bool {
        let Some(device) = lock(&self.0).and_then(|shared| shared.device.clone()) else { return false };
        let device = device.to_lowercase();
        strings.iter().any(|s| s.to_lowercase().contains(&device))
    }
}

pub struct NavBridge {
    shared: Arc<Mutex<Shared>>,
    /// When the last frame ran, for the time the app's 3D mouse motion stands for.
    last_frame: Option<Instant>,
}

impl NavBridge {
    /// Headless lifecycle tests do not start the device-app reader.
    #[cfg(test)]
    pub fn inactive() -> Self {
        Self { shared: Arc::new(Mutex::new(Shared::default())), last_frame: None }
    }

    pub fn start(ctx: &Context) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (worker_ctx, worker_state) = (ctx.clone(), Arc::clone(&shared));
        if let Err(error) = std::thread::Builder::new().name("solidcraft-nav-bridge".into()).spawn(move || reader(worker_ctx, worker_state)) {
            log::warn!("navigation bridge: reader could not start: {error}");
        }
        Self { shared, last_frame: None }
    }

    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    pub fn claim(&self) -> Claim {
        Claim(Arc::clone(&self.shared))
    }

    /// Whether the connected device app sends a 3D mouse's input (`motion` or `button`), so its
    /// device is the 3D mouse read and the 3D mouse reader waits until it goes.
    pub fn reads_3d_mouse(&self) -> bool {
        lock(&self.shared).is_some_and(|shared| shared.cap_device().is_some())
    }

    /// The keys of the device app's 3D mouse, for `buttons_hook`, while it is the one read.
    pub fn buttons(&self) -> Option<Buttons> {
        let mut shared = lock(&self.shared)?;
        let device = shared.cap_device()?;
        let generation = shared.generation;
        let cap = shared.cap.as_mut()?;
        Some(Buttons { device: Some(device), down: cap.down, taps: std::mem::take(&mut cap.taps), generation, ..Default::default() })
    }

    /// Each frame: passes the preferences to the reader, and the motion and views since the last
    /// frame to the view. Motion that arrived while the window had no focus is dropped with it.
    pub fn tick(&mut self, app: &mut SolveApp, ctx: &Context) {
        self.tick_at(app, ctx, Instant::now());
    }

    fn tick_at(&mut self, app: &mut SolveApp, ctx: &Context, now: Instant) {
        let wanted = Some(app.preferences.nav_bridge_port).filter(|port| app.preferences.nav_bridge_enabled && *port != 0);
        let Some((motion, views, connected, cap)) = lock(&self.shared).map(|mut shared| {
            shared.wanted = wanted;
            let cap = shared.cap_device().zip(shared.cap.as_mut().map(|cap| (cap.shares, cap.at, std::mem::take(&mut cap.arrived))));
            (std::mem::take(&mut shared.motion), std::mem::take(&mut shared.views), shared.connected.clone(), cap)
        }) else {
            return;
        };
        app.space_mouse.bridge = connected.filter(|_| wanted.is_some());
        if !motion.is_still() || !views.is_empty() {
            bridge_frame(app, ctx, motion, &views);
        }
        // `navigate_frame` takes a long gap as a short frame, so the first frame of motion moves too.
        let seconds = self.last_frame.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
        self.last_frame = Some(now);
        match cap {
            Some((device, (shares, at, arrived))) => {
                let fresh = at.is_some_and(|at| now.saturating_duration_since(at) < MOTION_HOLD);
                cap_shares_frame(app, ctx, device, if fresh { shares } else { [0.0; 6] }, arrived, seconds);
            }
            None => {
                // The app went (or stopped being read): a 3D mouse reader names its own device each
                // frame, and without one there is none.
                if app.space_mouse.device.as_deref().is_some_and(|device| device.starts_with(solidcraft_ui_egui::space_mouse::BRIDGE_DEVICE_PREFIX)) {
                    app.space_mouse.device = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::time::Instant;

    fn feed(shared: &mut Shared, mode: &mut Mode, text: &str) -> bool {
        let mut news = false;
        Lines::default().feed(text.as_bytes(), |line| news |= consume(line, mode, shared));
        news
    }

    #[test]
    fn axis_motion_orbits_pans_or_zooms_as_the_mode_says() {
        let (mut shared, mut mode) = (Shared::default(), Mode::default());
        assert!(feed(&mut shared, &mut mode, "{\"t\":\"axis\",\"x\":3,\"y\":-2}\n{\"t\":\"axis\",\"x\":1.5,\"y\":0}\n"));
        assert_eq!(shared.motion, BridgeMotion { orbit: [4.5, -2.0], ..Default::default() });
        feed(&mut shared, &mut mode, "{\"t\":\"mode\",\"mode\":\"pan\",\"on\":true}\n{\"t\":\"axis\",\"x\":5,\"y\":6}\n");
        assert_eq!(mode, Mode::Pan);
        assert_eq!(shared.motion.pan, [5.0, 6.0]);
        feed(&mut shared, &mut mode, "{\"t\":\"mode\",\"mode\":\"zoom\",\"on\":true}\n{\"t\":\"axis\",\"x\":0,\"y\":-16}\n");
        assert_eq!(shared.motion.zoom, 2.0, "up zooms in, 8 points a step");
        // Off, whichever mode it names, is back to orbit.
        feed(&mut shared, &mut mode, "{\"t\":\"mode\",\"mode\":\"pan\",\"on\":false}\n");
        assert_eq!(mode, Mode::Orbit);
        // The ring's steps add up with the zoom mode's.
        feed(&mut shared, &mut mode, "{\"t\":\"zoom\",\"d\":-0.5}\n");
        assert_eq!(shared.motion.zoom, 1.5);
        // Roll adds up in points, whatever the mode.
        feed(&mut shared, &mut mode, "{\"t\":\"roll\",\"d\":10}\n{\"t\":\"roll\",\"d\":-4}\n");
        assert_eq!(shared.motion.roll, 6.0);
    }

    #[test]
    fn motion_rest_and_keys_are_a_3d_mouses_input() {
        let (mut shared, mut mode) = (Shared::default(), Mode::default());
        assert!(shared.cap.is_none(), "no 3D mouse before the app sends its input");
        assert!(feed(&mut shared, &mut mode, "{\"t\":\"motion\",\"tx\":0.5,\"rx\":-0.25,\"rz\":\"x\"}\n"));
        let cap = shared.cap.unwrap_or_default();
        assert_eq!(cap.shares, [0.5, 0.0, 0.0, -0.25, 0.0, 0.0], "an axis left out or not a number is 0");
        assert!(cap.at.is_some() && cap.arrived);
        // Each motion replaces the last: it is the cap's deflection, not a distance.
        feed(&mut shared, &mut mode, "{\"t\":\"motion\",\"ry\":0.1}\n");
        assert_eq!(shared.cap.unwrap_or_default().shares, [0.0, 0.0, 0.0, 0.0, 0.1, 0.0]);
        feed(&mut shared, &mut mode, "{\"t\":\"rest\"}\n");
        assert_eq!(shared.cap.unwrap_or_default().shares, [0.0; 6]);
        assert!(shared.motion.is_still(), "none of it is drag-like motion");
        // Keys by number from 1: down and up, a tap kept until the frame takes it.
        feed(&mut shared, &mut mode, "{\"t\":\"button\",\"key\":3,\"down\":true}\n{\"t\":\"button\",\"key\":3,\"down\":false}\n");
        let cap = shared.cap.unwrap_or_default();
        assert!(!cap.down.contains(3) && cap.taps.contains(3));
        for bad in ["{\"t\":\"button\",\"key\":0,\"down\":true}", "{\"t\":\"button\",\"key\":256,\"down\":true}", "{\"t\":\"button\",\"key\":-1}"] {
            assert!(!feed(&mut shared, &mut mode, &format!("{bad}\n")), "{bad}");
        }
        assert_eq!(shared.cap.unwrap_or_default().taps, ButtonSet::of(3));
    }

    /// A focused app with a document open, the bridge on and a device app connected that reads `device`.
    fn connected_app(bridge: &NavBridge) -> (SolveApp, Context) {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        app.preferences.nav_bridge_enabled = true;
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
        let mut shared = bridge.shared.lock().unwrap();
        shared.wanted = Some(app.preferences.nav_bridge_port);
        shared.connected = Some("Rotatrix".into());
        drop(shared);
        (app, ctx)
    }

    /// `motion` over the bridge hands the view what the same values from a 3D mouse on HID do, with
    /// every 3D mouse preference applied, and the app's device is the 3D mouse read.
    #[test]
    fn a_device_apps_motion_reaches_the_view_as_a_3d_mouses_would() {
        use solidcraft_ui_egui::prefs::SpaceMouseMotion;
        use solidcraft_ui_egui::space_mouse::{Axes, DriverMapping, navigate_frame};
        let line = "{\"t\":\"motion\",\"tx\":0.5,\"ty\":-0.25,\"tz\":0.1,\"rx\":0.4,\"ry\":-0.3,\"rz\":0.2}\n";
        let cap = Axes { translation: [185, -103, 53], rotation: [152, -119, 86] };
        for model in [SpaceMouseMotion::Object, SpaceMouseMotion::TargetCamera] {
            for reverse in [[false; 6], [false, true, false, false, false, true]] {
                let mut bridge = NavBridge::inactive();
                let (mut app, ctx) = connected_app(&bridge);
                let (mut hid, _) = connected_app(&NavBridge::inactive());
                for app in [&mut app, &mut hid] {
                    app.preferences.space_mouse_motion = model;
                    app.preferences.space_mouse_reverse = reverse;
                    app.preferences.space_mouse_axis_speed = [1.0, 2.0, 1.0, 0.5, 1.0, 1.0];
                }
                assert!(!bridge.reads_3d_mouse());
                let start = Instant::now();
                bridge.tick_at(&mut app, &ctx, start);
                assert_eq!(app.space_mouse.device, None, "drag-like messages alone are no 3D mouse");
                {
                    let mut shared = bridge.shared.lock().unwrap();
                    let mut mode = Mode::default();
                    Lines::default().feed(line.as_bytes(), |l| {
                        consume_at(l, &mut mode, &mut shared, start);
                    });
                }
                assert!(bridge.reads_3d_mouse());
                let now = start + Duration::from_millis(16);
                bridge.tick_at(&mut app, &ctx, now);
                hid.space_mouse.device = Some("hid 046d:c62b".into());
                navigate_frame(&mut hid, &ctx, DriverMapping::object_mode(), cap, 0.016);
                assert_eq!(app.space_mouse.device.as_deref(), Some("bridge Rotatrix"));
                let handed = app.space_mouse.motion.expect("the motion reached the view");
                let expected = hid.space_mouse.motion.expect("the cap's motion reached the view");
                assert_eq!(handed.motion, expected.motion, "{model:?} {reverse:?}");
                assert!((handed.seconds - expected.seconds).abs() < 1e-9);
                assert_eq!(app.viewport.device_motion, Some(handed), "as a 3D mouse's, not as a drag");
                // Held without anything new past the hold, it reads as rest.
                bridge.tick_at(&mut app, &ctx, now + MOTION_HOLD);
                assert_eq!(app.space_mouse.motion, None, "an app that went quiet doesn't keep the view turning");
            }
        }
    }

    /// The app's keys go to the Buttons section under its device, and a reconnect is a new connection.
    #[test]
    fn a_device_apps_keys_are_its_3d_mouses_buttons() {
        let bridge = NavBridge::inactive();
        let _ = connected_app(&bridge);
        assert_eq!(bridge.buttons(), None, "not a 3D mouse until it sends its input");
        {
            let mut shared = bridge.shared.lock().unwrap();
            shared.device = Some("Rotatrix ball".into());
            feed(&mut shared, &mut Mode::default(), "{\"t\":\"button\",\"key\":2,\"down\":true}\n");
        }
        let seen = bridge.buttons().unwrap();
        assert_eq!(seen.device.as_deref(), Some("bridge Rotatrix ball"), "the device it named, else the app");
        assert_eq!((seen.down, seen.taps), (ButtonSet::of(2), ButtonSet::of(2)));
        assert_eq!(bridge.buttons().unwrap().taps, ButtonSet::EMPTY, "a tap is taken once");
        bridge.shared.lock().unwrap().wanted = None;
        assert_eq!(bridge.buttons(), None, "the bridge switched off reads nothing");
    }

    #[test]
    fn views_are_queued_by_their_known_names_only() {
        let (mut shared, mut mode) = (Shared::default(), Mode::default());
        assert!(feed(&mut shared, &mut mode, "{\"t\":\"view\",\"name\":\"iso\"}\n{\"t\":\"view\",\"name\":\"fit\"}\n"));
        assert!(!feed(&mut shared, &mut mode, "{\"t\":\"view\",\"name\":\"ISO\"}\n{\"t\":\"view\",\"name\":\"../etc\"}\n{\"t\":\"view\"}\n"));
        assert_eq!(shared.views, ["iso", "fit"]);
        let flood = "{\"t\":\"view\",\"name\":\"top\"}\n".repeat(100);
        feed(&mut shared, &mut mode, &flood);
        assert_eq!(shared.views.len(), MAX_VIEWS);
    }

    #[test]
    fn hostile_lines_never_move_the_view_out_of_range() {
        let (mut shared, mut mode) = (Shared::default(), Mode::default());
        let lines = [
            "not json",
            "{\"t\":\"axis\",\"x\":\"5\",\"y\":null}",
            "{\"t\":\"axis\",\"x\":1e308,\"y\":-1e308}",
            "{\"t\":\"axis\",\"x\":1e999}",
            "{\"t\":\"zoom\",\"d\":[1]}",
            "{\"t\":\"roll\",\"d\":1e999}",
            "{\"t\":\"roll\",\"d\":\"7\"}",
            "{\"t\":42}",
            "[1,2,3]",
            "{\"t\":\"mode\",\"mode\":{\"x\":1},\"on\":\"yes\"}",
            "\u{0}\u{1}\u{2}",
        ];
        for line in lines {
            Lines::default().feed(format!("{line}\n").as_bytes(), |l| {
                consume(l, &mut mode, &mut shared);
            });
        }
        let limit = solidcraft_ui_egui::space_mouse::BRIDGE_MAX_STEP;
        let values = shared.motion.orbit.into_iter().chain(shared.motion.pan).chain([shared.motion.zoom, shared.motion.roll]);
        for value in values {
            assert!(value.is_finite() && value.abs() <= limit, "{value}");
        }
        assert_eq!(mode, Mode::Orbit);
        // Invalid UTF-8 is no message either.
        assert!(!consume(&[0xff, 0xfe, b'{', b'}'], &mut mode, &mut shared));
    }

    #[test]
    fn lines_split_across_reads_and_long_ones_are_skipped_to_their_end() {
        let mut got = Vec::new();
        let mut lines = Lines::default();
        for part in ["{\"t\":", "\"zoom\"}\r\n{\"a\"", ":1}\n"] {
            lines.feed(part.as_bytes(), |line| got.push(String::from_utf8_lossy(line).to_string()));
        }
        assert_eq!(got, ["{\"t\":\"zoom\"}", "{\"a\":1}"]);
        got.clear();
        let long = vec![b'x'; MAX_LINE * 3];
        lines.feed(&long, |line| got.push(String::from_utf8_lossy(line).to_string()));
        lines.feed(&long, |line| got.push(String::from_utf8_lossy(line).to_string()));
        assert!(lines.line.len() <= MAX_LINE + 1, "never holds more than one line");
        lines.feed(b"tail\nnext\n", |line| got.push(String::from_utf8_lossy(line).to_string()));
        assert_eq!(got, ["next"], "the long line is dropped to its newline, the next one read");
    }

    #[test]
    fn the_device_app_names_itself_and_the_device_it_leaves_alone() {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let claim = Claim(Arc::clone(&shared));
        let strings = ["STMicroelectronics".to_string(), "MAKMOUSE 3D".to_string()];
        assert!(!claim.claims(&strings), "nothing is claimed before an app says so");
        let mut mode = Mode::default();
        if let Ok(mut shared) = shared.lock() {
            let hello = format!("{{\"t\":\"hello\",\"server\":\"Dev\\u0007App {}\",\"device\":\"makmouse\"}}\n", "x".repeat(200));
            feed(&mut shared, &mut mode, &hello);
            assert_eq!(shared.connected.as_deref().map(|n| n.chars().count()), Some(MAX_NAME));
            assert!(shared.connected.as_deref().is_some_and(|n| n.starts_with("DevApp")));
        }
        assert!(claim.claims(&strings), "the name matches ignoring case");
        assert!(!claim.claims(&["3Dconnexion".to_string(), "SpaceMouse Compact".to_string()]), "another 3D mouse stays the reader's");
    }

    /// Waits until `check` holds, or fails after a few seconds.
    fn wait_for(what: &str, mut check: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !check() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_connection_says_hello_reads_the_stream_and_ends_when_the_bridge_is_switched_off() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Mutex::new(Shared { wanted: Some(port), ..Default::default() }));
        let client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let worker = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || serve(client, port, &Context::default(), &shared))
        };
        let mut hello_line = String::new();
        BufReader::new(server.try_clone().unwrap()).read_line(&mut hello_line).unwrap();
        let hello: Value = serde_json::from_str(&hello_line).unwrap();
        assert_eq!((hello["t"].as_str(), hello["app"].as_str()), (Some("hello"), Some("solidcraft")));
        server
            .write_all(b"{\"t\":\"hello\",\"server\":\"MAKMOUSE\",\"device\":\"MAKMOUSE\"}\n{\"t\":\"axis\",\"x\":2,\"y\":1}\n{\"t\":\"view\",\"name\":\"top\"}\n")
            .unwrap();
        wait_for("the stream", || shared.lock().is_ok_and(|s| s.motion.orbit == [2.0, 1.0] && s.views == ["top"]));
        assert_eq!(shared.lock().unwrap().connected.as_deref(), Some("MAKMOUSE"));
        // Switched off: the connection ends and what it had is forgotten.
        shared.lock().unwrap().wanted = None;
        worker.join().unwrap();
        let after = shared.lock().unwrap();
        assert!(after.connected.is_none() && after.device.is_none() && after.motion.is_still() && after.views.is_empty());
    }

    #[test]
    fn a_closed_connection_forgets_the_app() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Mutex::new(Shared { wanted: Some(port), ..Default::default() }));
        let client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let (server, _) = listener.accept().unwrap();
        let worker = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || serve(client, port, &Context::default(), &shared))
        };
        wait_for("the connection", || shared.lock().is_ok_and(|s| s.connected.is_some()));
        drop(server);
        worker.join().unwrap();
        let after = shared.lock().unwrap();
        assert_eq!((after.connected.as_deref(), after.wanted), (None, Some(port)), "still wanted, so the reader connects again");
    }

    #[test]
    fn each_frame_hands_the_view_the_motion_and_passes_the_preferences_on() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
        let mut bridge = NavBridge::inactive();
        let queue = |bridge: &NavBridge| {
            let mut shared = bridge.shared.lock().unwrap();
            shared.connected = Some("MAKMOUSE".into());
            shared.motion = BridgeMotion { orbit: [10.0, 0.0], ..Default::default() };
        };
        // Off (the default): nothing is wanted, nothing reaches the view.
        queue(&bridge);
        bridge.tick(&mut app, &ctx);
        assert_eq!(bridge.shared.lock().unwrap().wanted, None);
        assert!(app.viewport.bridge_motion.is_none() && app.space_mouse.bridge.is_none());
        // On: the port is passed to the reader and the motion to the view, once.
        app.preferences.nav_bridge_enabled = true;
        app.preferences.nav_bridge_port = 9123;
        queue(&bridge);
        bridge.tick(&mut app, &ctx);
        assert_eq!(bridge.shared.lock().unwrap().wanted, Some(9123));
        assert_eq!(app.space_mouse.bridge.as_deref(), Some("MAKMOUSE"));
        assert_eq!(app.viewport.bridge_motion.map(|m| m.orbit), Some([10.0, 0.0]));
        assert!(bridge.shared.lock().unwrap().motion.is_still(), "taken, not handed over twice");
        // Port 0 is no port.
        app.preferences.nav_bridge_port = 0;
        bridge.tick(&mut app, &ctx);
        assert_eq!(bridge.shared.lock().unwrap().wanted, None);
    }
}
