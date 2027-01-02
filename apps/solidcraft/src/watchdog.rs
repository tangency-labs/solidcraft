//! When SolidCraft dies outright (a crash inside a graphics driver, say), it starts again at once
//! into the designs that were open, with nothing lost.
//!
//! - **Windows and Linux:** the normal launch is a small watchdog that runs the app as its child
//!   ([`supervise`]) and waits. When the child dies from a crash (a crash signal on Linux, an
//!   exception code on Windows, a Rust panic's exit code), the watchdog starts it again as a crash
//!   restart ([`Restart`]). Anything else is a plain exit and the watchdog ends with the child's
//!   exit code: a quit, the window closed, `kill`, Task Manager's End task, a shutdown. A stop
//!   signal sent to the watchdog itself is passed on to the app (Linux).
//! - **macOS:** Finder hands files and links only to the process Launch Services started, so that
//!   process stays the app; it starts a helper ([`WATCH_ARG`], [`start_helper`]) that waits for the
//!   app to end. The app can't tell the helper its exit status, so the helper starts it again only
//!   when the app's native crash handler recorded a crash (`native_crash_macos`).
//!
//! The crash restart opens the design files the crashed runs had open and recovers their unsaved
//! designs at once (`recovery_ui::restore_after_crash`), then says so in one line ([`note`]).
//! The recovery copy of each design follows every change (`Autosaves::keep_current`); the record
//! of open designs says whether any copy was behind, and the crashed run's journal
//! (`crash::dead_session`) whether changes came after the copy. A run is told apart by its process
//! id and when it ran ([`Run`]): process ids repeat (in Flatpak every start may get the same one).
//!
//! A second crash within [`WINDOW_SECS`] starts again on the software renderer, unless the crash
//! is known not to be in the graphics. On Linux, a crash of that software launch retries with Mesa
//! OpenGL. A third starts normally, offering the unsaved designs and showing the crash report,
//! instead of restoring them by itself. After that the watchdog stops
//! ([`MAX_CRASHES`]).
//!
//! Each start a watchdog makes carries a one-use token file ([`CHILD_ENV`]): the child claims it
//! by deleting it ([`claim`]), so a later SolidCraft that inherited the variable (a restart, a new
//! window) is never taken for a supervised child. A run that ends on purpose (a quit under way, the
//! abort after a lost graphics device) says so first ([`leaving`]), so a crash while it closes
//! starts nothing again.
//!
//! Off with `SOLIDCRAFT_WATCHDOG=0`, and when the control channel is asked for on the command line
//! or in the environment (scripts and agents see a crash as it is); `SOLIDCRAFT_WATCHDOG=1`
//! supervises those too.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use solidcraft_engine::recovery::Run;

/// The token file a watchdog made for this start ([`claim`]).
pub const CHILD_ENV: &str = "SOLIDCRAFT_WATCHDOG_CHILD";
/// `0`: no watchdog; `1`: a watchdog even with the control channel.
pub const MODE_ENV: &str = "SOLIDCRAFT_WATCHDOG";
/// The macOS helper's argument ([`helper`]).
pub const WATCH_ARG: &str = "--crash-watch";
/// What the macOS helper watches ([`Watch`]), as JSON.
#[cfg(any(target_os = "macos", test))]
const WATCH_ENV: &str = "SOLIDCRAFT_CRASH_WATCH";
/// Crashes this close together count as repeats (seconds).
pub const WINDOW_SECS: u64 = 600;
/// Crashes within [`WINDOW_SECS`] after which the watchdog stops starting the app again.
pub const MAX_CRASHES: usize = 3;
/// A token file is at most this big.
const MAX_TOKEN_BYTES: u64 = 64 << 10;

/// What a crash restart carries, in its token file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restart {
    /// The runs that crashed within [`WINDOW_SECS`], the last one last: a restart that crashed
    /// before it got its designs back hands them on.
    pub crashed: Vec<Run>,
    /// Open the crashed runs' designs and recover their unsaved ones without asking.
    pub restore: bool,
    /// This start runs on the software renderer.
    pub software: bool,
    /// The previous software-renderer launch crashed in graphics: on Linux, try Mesa OpenGL.
    #[serde(default)]
    pub software_failed: bool,
    /// The last crash was in the graphics (`Some(true)`), known not to be (`Some(false)`), or unknown.
    pub graphics: Option<bool>,
}

/// How a child ended.
#[cfg(any(not(target_os = "macos"), test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    /// Ended by itself or on purpose: the exit code to end with.
    Plain(i32),
    /// Crashed: what with, and the exit code to end with if nothing starts again.
    Crash(String, i32),
}

/// What to do after a crash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Start again into the designs, `software` or not.
    Restore { software: bool },
    /// Start again normally (offer the unsaved designs, show the crash report).
    Offer { software: bool },
    /// Stop starting it again.
    Stop,
}

/// Signals that are a crash rather than a request to stop.
#[cfg(all(unix, any(not(target_os = "macos"), test)))]
const CRASH_SIGNALS: &[i32] = &[
    signal_hook::consts::SIGSEGV,
    signal_hook::consts::SIGBUS,
    signal_hook::consts::SIGILL,
    signal_hook::consts::SIGFPE,
    signal_hook::consts::SIGABRT,
    signal_hook::consts::SIGSYS,
    signal_hook::consts::SIGTRAP,
];

/// The exit code of a Rust panic that left `main`.
#[cfg(any(not(target_os = "macos"), test))]
const PANIC_CODE: i32 = 101;

/// Windows codes in the exception range that are no crash: Ctrl+C or the console closing
/// (`STATUS_CONTROL_C_EXIT`), the user closing a window that stopped responding (`0xCFFFFFFF`),
/// and the program failing to load at all (a missing or bad DLL, a DLL that failed to start,
/// as at a logoff), which starting again would only repeat.
#[cfg(any(not(target_os = "macos"), test))]
const NOT_CRASHES: &[u32] = &[0xC000_013A, 0xCFFF_FFFF, 0xC000_0135, 0xC000_007B, 0xC000_0142];

/// How the child ended, from its exit status.
#[cfg(any(not(target_os = "macos"), test))]
pub fn classify(status: &std::process::ExitStatus) -> Exit {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            let code = 128 + signal;
            return if CRASH_SIGNALS.contains(&signal) { Exit::Crash(format!("signal {signal}"), code) } else { Exit::Plain(code) };
        }
    }
    classify_code(status.code().unwrap_or(1))
}

/// An exit code: on Windows an exception (`0xCxxxxxxx`, a breakpoint, the C runtime's abort) is a
/// crash, but for [`NOT_CRASHES`]; everywhere a panic out of `main` is. Task Manager's End task
/// ends with 1: plain.
#[cfg(any(not(target_os = "macos"), test))]
pub fn classify_code(code: i32) -> Exit {
    let bits = code as u32;
    if code == PANIC_CODE {
        return Exit::Crash("panic".into(), code);
    }
    let exception = (0xC000_0000..0xD000_0000).contains(&bits) && !NOT_CRASHES.contains(&bits);
    if cfg!(windows) && (exception || bits == 0x8000_0003 || code == 3) {
        return Exit::Crash(format!("exception 0x{bits:08x}"), code);
    }
    Exit::Plain(code)
}

/// What to do after the crash that `history` ends with (crash times, seconds since 1970, only
/// those within [`WINDOW_SECS`] of `now` count). `graphics`: whether this crash was in the
/// graphics (`None`: unknown, as for every crash on Linux). `software`: the run that crashed was
/// on the software renderer already.
pub fn next(history: &[u64], now: u64, graphics: Option<bool>, software: bool) -> Next {
    // A time after now (the clock moved back) still counts as recent.
    let recent = history.iter().filter(|t| now.saturating_sub(**t) <= WINDOW_SECS).count();
    // A repeat goes to the software renderer unless the crash is known to be elsewhere.
    let software = software || (recent >= 2 && graphics != Some(false));
    match recent {
        n if n < MAX_CRASHES => Next::Restore { software },
        n if n == MAX_CRASHES => Next::Offer { software },
        _ => Next::Stop,
    }
}

/// Seconds since 1970.
fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Milliseconds since 1970: when a stop signal came, comparable between the app and its watchdog.
#[cfg(unix)]
fn now_millis() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Whether this launch should be watched: not with `SOLIDCRAFT_WATCHDOG=0`, nor for a launch
/// that only prints something or is a helper, nor with the control channel unless `1` asks.
pub fn wanted(args: &[OsString], mode: Option<&str>, control_env: bool) -> bool {
    let info = args.iter().any(|a| matches!(a.to_str(), Some("--version" | "-V" | "--help" | "-h" | "--crash-log" | "--gpu-probe" | WATCH_ARG)));
    match mode.map(str::trim) {
        Some("0") => false,
        Some("1") => !info,
        _ => !info && !control_env && !args.iter().any(|a| a == "--control"),
    }
}

fn wanted_here() -> bool {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let control_env = solidcraft_engine::geom::env::var("CONTROL_PORT").is_some_and(|p| !p.trim().is_empty());
    wanted(&args, std::env::var(MODE_ENV).ok().as_deref(), control_env)
}

/// A one-use token file for one start ([`claim`]).
struct Token(PathBuf);

impl Token {
    fn create(restart: Option<&Restart>) -> std::io::Result<Token> {
        use std::io::Write;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("solidcraft-watchdog-{}-{nanos}.json", std::process::id()));
        let body = serde_json::to_vec(&restart).map_err(std::io::Error::other)?;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        file.write_all(&body)?;
        Ok(Token(path))
    }

    /// The child said it is ending on purpose ([`leaving`]).
    #[cfg(any(not(target_os = "macos"), test))]
    fn left(&self) -> bool {
        leaving_marker(&self.0).is_file()
    }

    fn remove(&self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(leaving_marker(&self.0));
        let _ = std::fs::remove_file(stops_marker(&self.0));
    }
}

fn leaving_marker(token: &Path) -> PathBuf {
    token.with_extension("leaving")
}

/// The marker [`stop_received`] writes, beside the token (or beside its [`leaving_marker`]).
fn stops_marker(token: &Path) -> PathBuf {
    token.with_extension("stops")
}

/// When the child at `marker` ([`leaving_marker`]) said it last got a stop signal
/// ([`now_millis`]), if it has.
#[cfg(all(unix, not(target_os = "macos")))]
fn last_stop_of(marker: &Path) -> Option<u64> {
    std::fs::read_to_string(stops_marker(marker)).ok().and_then(|s| s.trim().parse().ok())
}

/// Whether the stop the watchdog got at `received` ([`now_millis`]) reached the app too, the app
/// having last got one at `app`: at most [`SAME_STOP_WITHIN`] before it, or any time after it
/// (then a stop from the watchdog would be a second one, and stop the app at once). One signal to
/// the whole group (Ctrl+C, a shutdown) reaches both at the same moment; each side notes the time
/// when its signal thread wakes, so either may be a little ahead. An earlier stop that reached
/// only the app is no reason to keep a later one from it (#34232).
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn same_stop(app: Option<u64>, received: u64) -> bool {
    let within = u64::try_from(SAME_STOP_WITHIN.as_millis()).unwrap_or(u64::MAX);
    app.is_some_and(|at| at.saturating_add(within) >= received)
}

/// How far apart the app's and the watchdog's notes of one stop signal can be ([`same_stop`]).
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
const SAME_STOP_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// This start's token, once claimed: the marker [`leaving`] writes.
static CLAIMED: OnceLock<PathBuf> = OnceLock::new();

/// macOS: the marker [`leaving`] writes for this run's helper ([`start_helper`]).
#[cfg(target_os = "macos")]
static HELPER_LEAVING: OnceLock<PathBuf> = OnceLock::new();

/// Claim the token a watchdog made for this start, if any: `Some` when this start is supervised,
/// holding the crash restart's details when it is one. A token already claimed (inherited by a
/// later start) or unreadable means this start is not supervised.
pub fn claim() -> Option<Option<Restart>> {
    claim_from(PathBuf::from(std::env::var_os(CHILD_ENV).filter(|p| !p.is_empty())?))
}

/// [`claim`] the token at `path`.
fn claim_from(path: PathBuf) -> Option<Option<Restart>> {
    if !path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("solidcraft-watchdog-")) {
        return None;
    }
    let body = std::fs::metadata(&path).ok().filter(|m| m.is_file() && m.len() <= MAX_TOKEN_BYTES).and_then(|_| std::fs::read(&path).ok())?;
    // Deleting it is the claim: whoever deletes it first is the supervised start.
    std::fs::remove_file(&path).ok()?;
    let _ = CLAIMED.set(path);
    Some(serde_json::from_slice::<Option<Restart>>(&body).ok().flatten())
}

/// This run is ending on purpose (a quit under way, the abort after a lost graphics device): a
/// crash from here on is not started again.
pub fn leaving() {
    if let Some(token) = CLAIMED.get() {
        let _ = std::fs::write(leaving_marker(token), b"leaving");
    }
    #[cfg(target_os = "macos")]
    if let Some(marker) = HELPER_LEAVING.get() {
        let _ = std::fs::write(marker, b"leaving");
    }
}

/// The system has just asked this run to stop (`system_quit`): its time goes beside the token. The
/// watchdog, if it got the same stop (Ctrl+C in a terminal, a shutdown), then does not pass it on a
/// second time while the app is still closing: a second signal would stop it at once, as an
/// unclean exit (#34232). A stop that reached only the watchdog, later, still goes on.
#[cfg(unix)]
pub fn stop_received() {
    if let Some(token) = CLAIMED.get() {
        let _ = std::fs::write(stops_marker(token), now_millis().to_string());
    }
}

/// What a crashed run's journal says, from the crash folder, if anything.
pub fn dead_session(run: &Run) -> Option<solidcraft_engine::crash::DeadSession> {
    solidcraft_engine::crash::default_dir().and_then(|dir| solidcraft_engine::crash::dead_session(&dir, run))
}

/// Whether a crash was in the graphics, as far as its journal tells: unknown without a native
/// crash record or a graphics startup step.
fn graphics_of(dead: Option<&solidcraft_engine::crash::DeadSession>) -> Option<bool> {
    dead.filter(|d| d.native || d.graphics).map(|d| d.graphics)
}

/// The decision after `run` crashed, `before` being the restart it was, if it was one. `crashes`:
/// the crash folder, whose journal says whether the crash was in the graphics.
fn after_crash(run: Run, before: Option<&Restart>, crashes: Option<&Path>) -> Option<Restart> {
    let now = now_secs();
    // The earlier crashes that still count; this one always does, whatever the clock did.
    let mut crashed: Vec<Run> = before.map(|r| r.crashed.clone()).unwrap_or_default();
    crashed.retain(|r| now.saturating_sub(r.to) <= WINDOW_SECS);
    crashed.push(run);
    let history: Vec<u64> = crashed.iter().map(|r| r.to).collect();
    let dead = crashes.and_then(|dir| solidcraft_engine::crash::dead_session(dir, &run));
    let graphics = graphics_of(dead.as_ref());
    let (restore, software) = match next(&history, now, graphics, before.is_some_and(|r| r.software)) {
        Next::Restore { software } => (true, software),
        Next::Offer { software } => (false, software),
        Next::Stop => return None,
    };
    let software_failed = before.is_some_and(|r| r.software) && graphics != Some(false);
    Some(Restart { crashed, restore, software, software_failed, graphics })
}

#[cfg(target_os = "linux")]
fn mesa_egl_manifest() -> Option<PathBuf> {
    ["/etc/glvnd/egl_vendor.d/50_mesa.json", "/usr/local/share/glvnd/egl_vendor.d/50_mesa.json", "/usr/share/glvnd/egl_vendor.d/50_mesa.json"]
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
}

/// Start the next process with Mesa's software OpenGL driver after Vulkan's software driver crashed.
#[cfg(target_os = "linux")]
fn software_opengl(command: &mut std::process::Command, mesa: &Path) {
    command
        .env(crate::startup::WGPU_BACKEND_ENV, "gl")
        .env("LIBGL_ALWAYS_SOFTWARE", "1")
        .env("__EGL_VENDOR_LIBRARY_FILENAMES", mesa)
        .env(crate::startup::SOFTWARE_GL_ENV, "1");
}

/// The command for one start of the app, `restart` describing a crash restart.
fn command(exe: &Path, args: &[OsString], token: &Token, restart: Option<&Restart>) -> std::process::Command {
    #[cfg(target_os = "linux")]
    let mesa = mesa_egl_manifest();
    #[cfg(not(target_os = "linux"))]
    let mesa = None;
    command_with_mesa(exe, args, token, restart, mesa.as_deref(), std::env::var_os(crate::startup::WGPU_BACKEND_ENV).is_some())
}

fn command_with_mesa(
    exe: &Path,
    args: &[OsString],
    token: &Token,
    restart: Option<&Restart>,
    mesa: Option<&Path>,
    backend_override: bool,
) -> std::process::Command {
    let mut command = std::process::Command::new(exe);
    command.args(args).env(CHILD_ENV, &token.0);
    if let Some(restart) = restart {
        // The desktop's start-up notice and focus token were used by the first start.
        command.env_remove("XDG_ACTIVATION_TOKEN").env_remove("DESKTOP_STARTUP_ID");
        if restart.software {
            command.env(crate::startup::RENDERER_ENV, "cpu");
        }
        #[cfg(target_os = "linux")]
        if restart.software_failed
            && !backend_override
            && let Some(mesa) = mesa
        {
            software_opengl(&mut command, mesa);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (mesa, backend_override);
    command
}

/// A stop asked of the watchdog, and the child to pass it to.
#[cfg(any(not(target_os = "macos"), test))]
#[derive(Default)]
pub struct Stop {
    /// A stop signal came: whatever the child ends with is not started again.
    pub requested: std::sync::atomic::AtomicBool,
    /// The last stop signal (0: none yet).
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    signal: std::sync::atomic::AtomicI32,
    /// The running child: its process id and the marker it writes once it is closing ([`leaving`]).
    child: std::sync::Mutex<Option<(u32, PathBuf)>>,
    /// Stop signals received so far, and the last one passed on: one stop goes on once, however
    /// many ways it reaches the child; another stop goes on again (a stuck app's second stop).
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    stops: std::sync::atomic::AtomicU32,
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    passed: std::sync::Mutex<(u32, u32)>,
    /// When the last stop signal came ([`now_millis`]), to tell whether the app got it too.
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    received_at: std::sync::atomic::AtomicU64,
}

/// How long the app has to show that a stop signal reached it too (a shutdown, Ctrl+C in a
/// terminal), by starting to close, before the watchdog passes the signal on.
#[cfg(all(unix, not(target_os = "macos")))]
const PASS_ON_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

#[cfg(any(not(target_os = "macos"), test))]
impl Stop {
    fn set_child(&self, child: Option<(u32, PathBuf)>) {
        if let Ok(mut c) = self.child.lock() {
            *c = child;
        }
    }

    /// Linux: pass the last stop signal on to the running child, on a thread of its own, unless
    /// within [`PASS_ON_AFTER`] the child starts closing or says it got this stop itself, at about
    /// the time the watchdog did ([`stop_received`], [`same_stop`]): the signal reached it too, and
    /// a second one would stop it at once, `system_quit`. Closing can take longer than that
    /// (#34232).
    #[cfg(all(unix, not(target_os = "macos")))]
    fn pass_on(self: &std::sync::Arc<Self>) {
        let stop = self.clone();
        let request = self.stops.load(std::sync::atomic::Ordering::SeqCst);
        let received = self.received_at.load(std::sync::atomic::Ordering::SeqCst);
        let spawned = std::thread::Builder::new().name("watchdog stop".into()).spawn(move || {
            std::thread::sleep(PASS_ON_AFTER);
            let Some((pid, marker)) = stop.child.lock().ok().and_then(|c| c.clone()) else { return };
            if marker.is_file() || same_stop(last_stop_of(&marker), received) || !stop.first_pass(pid, request) {
                return;
            }
            let sig = match stop.signal.load(std::sync::atomic::Ordering::SeqCst) {
                signal_hook::consts::SIGHUP => rustix::process::Signal::HUP,
                signal_hook::consts::SIGINT => rustix::process::Signal::INT,
                _ => rustix::process::Signal::TERM,
            };
            if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw)
                && let Err(e) = rustix::process::kill_process(pid, sig)
            {
                log::warn!("watchdog: passing the stop on: {e}");
            }
        });
        if let Err(e) = spawned {
            log::warn!("watchdog: passing the stop on: {e}");
        }
    }

    #[cfg(not(all(unix, not(target_os = "macos"))))]
    fn pass_on(self: &std::sync::Arc<Self>) {}

    /// Linux: the watchdog got the stop signal `signal`.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn received(self: &std::sync::Arc<Self>, signal: i32) {
        self.signal.store(signal, std::sync::atomic::Ordering::SeqCst);
        self.received_at.store(now_millis(), std::sync::atomic::Ordering::SeqCst);
        self.stops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.requested.store(true, std::sync::atomic::Ordering::SeqCst);
        self.pass_on();
    }

    /// Whether stop number `request` is the first to go on to `pid` (and now has).
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    fn first_pass(&self, pid: u32, request: u32) -> bool {
        let Ok(mut passed) = self.passed.lock() else { return false };
        if *passed == (pid, request) {
            return false;
        }
        *passed = (pid, request);
        true
    }
}

/// Windows and Linux: when this launch should be watched, become the watchdog: run the app as a
/// child, start it again after a crash, and end with its exit code. Returns (doing nothing) when
/// this launch is the app: supervised already, not to be watched, or when the child can't be
/// started at all (the app then runs here, unwatched, as before).
#[cfg(not(target_os = "macos"))]
pub fn supervise() {
    if std::env::var_os(CHILD_ENV).is_some_and(|t| Path::new(&t).is_file()) || !wanted_here() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let stop = std::sync::Arc::new(Stop::default());
    #[cfg(all(unix, not(target_os = "macos")))]
    pass_on_stop_signals(&stop);
    let crashes = solidcraft_engine::crash::default_dir();
    let Some(code) = run(&exe, &args, &[], crashes.as_deref(), &stop, |_| {}) else { return };
    std::process::exit(code);
}

/// Linux: a stop signal (SIGTERM, SIGINT, SIGHUP) sent to the watchdog goes on to the app, which
/// closes as it would have (`system_quit`); whatever it then ends with is not started again. When
/// the app got the signal too (a shutdown, Ctrl+C in a terminal), it is not sent twice
/// ([`Stop::pass_on`]).
#[cfg(all(unix, not(target_os = "macos")))]
fn pass_on_stop_signals(stop: &std::sync::Arc<Stop>) {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let mut signals = match signal_hook::iterator::Signals::new([SIGTERM, SIGHUP, SIGINT]) {
        Ok(signals) => signals,
        Err(e) => {
            log::warn!("watchdog: stop signals: {e}");
            return;
        }
    };
    let stop = stop.clone();
    let spawned = std::thread::Builder::new().name("watchdog signals".into()).spawn(move || {
        for signal in signals.forever() {
            stop.received(signal);
        }
    });
    if let Err(e) = spawned {
        log::warn!("watchdog: stop signals: {e}");
    }
}

/// The watchdog's loop: start `exe` with `args` (and `env` added) until it ends without a crash or
/// crashes too often. `crashes`: the crash folder, whose journals say what a crash was. Returns the
/// exit code to end with, or `None` when not even the first start could be made. `started` sees the
/// restart each start is, if it is one (tests).
#[cfg(any(not(target_os = "macos"), test))]
pub fn run(
    exe: &Path,
    args: &[OsString],
    env: &[(&str, OsString)],
    crashes: Option<&Path>,
    stop: &std::sync::Arc<Stop>,
    mut started: impl FnMut(&Option<Restart>),
) -> Option<i32> {
    use std::sync::atomic::Ordering;
    let mut restart: Option<Restart> = None;
    let mut first = true;
    loop {
        let token = match Token::create(restart.as_ref()) {
            Ok(token) => token,
            Err(e) if first => {
                log::warn!("watchdog: no token file: {e}; running unwatched");
                return None;
            }
            Err(e) => {
                solidcraft_engine::note!("SolidCraft: could not start again after a crash: {e}");
                return Some(1);
            }
        };
        // Taken before the start: the run's copies and records are stamped at or after it.
        let from = now_secs();
        let mut command = command(exe, args, &token, restart.as_ref());
        command.envs(env.iter().map(|(k, v)| (*k, v)));
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                token.remove();
                if first {
                    log::warn!("watchdog: could not start the app: {e}; running unwatched");
                    return None;
                }
                solidcraft_engine::note!("SolidCraft: could not start again after a crash: {e}");
                return Some(1);
            }
        };
        first = false;
        stop.set_child(Some((child.id(), leaving_marker(&token.0))));
        // A stop that came while this start was being made goes on to it.
        if stop.requested.load(Ordering::SeqCst) {
            stop.pass_on();
        }
        started(&restart);
        let status = child.wait();
        stop.set_child(None);
        let ran = Run { pid: child.id(), from, to: now_secs() };
        let left = token.left();
        token.remove();
        let Ok(status) = status else { return Some(1) };
        if let Some(dir) = crashes {
            solidcraft_engine::crash::record_exit(dir, &ran, status);
        }
        let (why, code) = match classify(&status) {
            Exit::Plain(code) => return Some(code),
            Exit::Crash(why, code) => (why, code),
        };
        if left || stop.requested.load(Ordering::SeqCst) {
            return Some(code);
        }
        match after_crash(ran, restart.as_ref(), crashes) {
            Some(again) => {
                solidcraft_engine::note!(
                    "SolidCraft: crashed ({why}); starting again{}{}",
                    if again.restore { " into the open designs" } else { " normally" },
                    if again.software { " on the software renderer" } else { "" }
                );
                restart = Some(again);
            }
            None => {
                solidcraft_engine::note!(
                    "SolidCraft: crashed ({why}) {} times within {} minutes; not starting again",
                    MAX_CRASHES + 1,
                    WINDOW_SECS / 60
                );
                return Some(code);
            }
        }
    }
}

/// What the macOS helper watches.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Watch {
    /// The app, and when it started (seconds since 1970).
    pid: u32,
    from: u64,
    /// The app's arguments, for starting it again.
    args: Vec<OsString>,
    /// Where the app's native crash handler writes what it caught (`crash::native_paths`).
    native: PathBuf,
    /// The marker [`leaving`] writes.
    leaving: PathBuf,
    /// The crash restart this run is, if it is one.
    restart: Option<Restart>,
}

/// macOS: the helper's stdin, held open for as long as the app runs. The system closes it when
/// the app ends, however it ends, and the helper wakes.
#[cfg(target_os = "macos")]
static HELPER: OnceLock<std::sync::Mutex<std::process::ChildStdin>> = OnceLock::new();

/// macOS: start the helper that starts the app again after a crash ([`helper`]). After the crash
/// folder is set up (`native`: where the native crash handler writes). `restart`: the crash
/// restart this run is, if it is one.
#[cfg(target_os = "macos")]
pub fn start_helper(native: Option<PathBuf>, restart: Option<&Restart>) {
    if !wanted_here() {
        return;
    }
    let (Some(native), Ok(exe)) = (native, std::env::current_exe()) else { return };
    let leaving = std::env::temp_dir().join(format!("solidcraft-watchdog-{}-{}.leaving", std::process::id(), now_secs()));
    let _ = HELPER_LEAVING.set(leaving.clone());
    let watch = Watch {
        pid: std::process::id(),
        from: now_secs().saturating_sub(5),
        args: std::env::args_os().skip(1).collect(),
        native,
        leaving,
        restart: restart.cloned(),
    };
    let Ok(watch) = serde_json::to_string(&watch) else { return };
    let spawned = std::process::Command::new(exe)
        .arg(WATCH_ARG)
        .env(WATCH_ENV, watch)
        .env_remove(CHILD_ENV)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn();
    match spawned {
        Ok(mut child) => {
            if let Some(stdin) = child.stdin.take() {
                let _ = HELPER.set(std::sync::Mutex::new(stdin));
            }
            // Reaped when it ends, so it never lingers as a zombie of this app.
            let _ = std::thread::Builder::new().name("crash watch".into()).spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log::warn!("watchdog: no crash helper: {e}"),
    }
}

/// macOS: the helper ([`WATCH_ARG`]). Waits for the app to end; when its native crash handler
/// recorded a crash and the app didn't say it was leaving, starts it again ([`after_crash`]).
/// Never returns.
#[cfg(target_os = "macos")]
pub fn helper() -> ! {
    use std::io::Read;
    let watch: Option<Watch> = std::env::var(WATCH_ENV).ok().and_then(|w| serde_json::from_str(&w).ok());
    let Some(watch) = watch else { std::process::exit(0) };
    // Returns once the app has ended: its end of the pipe closes with it.
    let mut sink = Vec::new();
    let _ = std::io::stdin().take(4096).read_to_end(&mut sink);
    let left = watch.leaving.is_file();
    let _ = std::fs::remove_file(&watch.leaving);
    if left || !watch.native.is_file() {
        std::process::exit(0);
    }
    let ran = Run { pid: watch.pid, from: watch.from, to: now_secs() };
    let crashes = solidcraft_engine::crash::default_dir();
    let Some(again) = after_crash(ran, watch.restart.as_ref(), crashes.as_deref()) else { std::process::exit(0) };
    let (Ok(exe), Ok(token)) = (std::env::current_exe(), Token::create(Some(&again))) else { std::process::exit(0) };
    if let Err(e) = command(&exe, &watch.args, &token, Some(&again)).spawn() {
        token.remove();
        solidcraft_engine::note!("SolidCraft: could not start again after a crash: {e}");
    }
    std::process::exit(0)
}

/// What a crash restart reopens ([`files_to_reopen`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reopen {
    /// The design files to open.
    pub files: Vec<String>,
    /// Copies the crashed runs' records said were behind; `None` when not known (a run left no
    /// record, a recorded file is gone, a count doesn't add up).
    pub behind: Option<usize>,
    /// Some run left a record: without one (it crashed before its first frame), the launch's own
    /// files are what to open.
    pub recorded: bool,
}

/// What a crash restart reopens: the design files the crashed runs had open, less those whose
/// unsaved copy is recovered instead (`recovery_ui::restore_after_crash`) and those that stopped a
/// start while being reopened (`stuck`, #5064).
pub fn files_to_reopen(recovery: &Path, runs: &[Run], stuck: &[String]) -> Reopen {
    let recovered: Vec<String> =
        solidcraft_engine::recovery::orphans(recovery).into_iter().filter(|e| runs.iter().any(|r| r.wrote(&e.id))).filter_map(|e| e.path).collect();
    let mut reopen = Reopen { behind: Some(0), ..Default::default() };
    for run in runs {
        let Some(open) = solidcraft_engine::recovery::open_designs_of(recovery, run) else {
            reopen.behind = None;
            continue;
        };
        reopen.recorded = true;
        reopen.behind = if open.missing > 0 { None } else { reopen.behind.and_then(|b| b.checked_add(open.behind)) };
        for f in open.files {
            if !reopen.files.contains(&f) && !recovered.contains(&f) && !stuck.contains(&f) {
                reopen.files.push(f);
            }
        }
    }
    reopen
}

/// What a crash restart tells the user: what happened, whether anything was lost, and the renderer
/// it now uses. `behind`: copies the crashed runs' records said were behind (`None`: unknown);
/// `dead`: what the last crashed run's journal says.
pub fn note(restart: &Restart, behind: Option<usize>, dead: Option<&solidcraft_engine::crash::DeadSession>) -> String {
    let what = if restart.graphics == Some(true) { "a graphics driver crash" } else { "a crash" };
    let mut note = if restart.restore {
        match dead {
            Some(d) if d.complete && d.changes_since_copy == 0 && behind == Some(0) => {
                format!("SolidCraft restarted after {what}; nothing was lost.")
            }
            Some(d) if d.complete && d.changes_since_copy > 0 => format!(
                "SolidCraft restarted after {what}. Your designs are back as last copied; the last {} before the crash may not be in them.",
                if d.changes_since_copy == 1 { "change".to_string() } else { format!("{} changes", d.changes_since_copy) }
            ),
            _ => format!("SolidCraft restarted after {what}. Your designs are back as last copied, which may miss the last changes."),
        }
    } else {
        format!(
            "SolidCraft crashed {} times within {} minutes, so this start doesn't reopen your designs by itself: their unsaved changes are offered for recovery.",
            restart.crashed.len(),
            WINDOW_SECS / 60
        )
    };
    if let Some(command) = dead.and_then(|d| d.in_flight.as_deref()) {
        note.push_str(&format!(" It crashed while running `{command}`, which didn't finish."));
    }
    if restart.software {
        note.push_str(" This session uses software rendering, which doesn't depend on the graphics driver.");
    }
    note
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the fake app does, from `SOLIDCRAFT_WATCHDOG_TEST`.
    const TEST_ENV: &str = "SOLIDCRAFT_WATCHDOG_TEST";
    /// The folder the fake app works in.
    const TEST_DIR: &str = "SOLIDCRAFT_WATCHDOG_TEST_DIR";

    fn args() -> Vec<OsString> {
        ["--exact", "watchdog::tests::fake_app", "--nocapture", "--test-threads=1"].into_iter().map(OsString::from).collect()
    }

    /// The fake app: `crash_with_edit` makes an unsaved design in its recovery folder (as the
    /// app's autosave does), records it open and crashes; restarted, it restores what the crash
    /// left and reports it. `clean` ends normally, `fail` with an error, `leave` says it is leaving
    /// and aborts, `crash` always crashes.
    #[test]
    fn fake_app() {
        // Only as the watchdog's child: the test run itself may see the variable another test set.
        let Ok(mode) = std::env::var(TEST_ENV) else { return };
        if std::env::var_os(CHILD_ENV).is_none() || !std::env::args().any(|a| a == "--exact") {
            return;
        }
        let dir = PathBuf::from(std::env::var_os(TEST_DIR).unwrap());
        let out = dir.join("out.txt");
        let restart = claim().expect("started by the watchdog");
        let log = |line: String| {
            let mut all = std::fs::read_to_string(&out).unwrap_or_default();
            all.push_str(&line);
            all.push('\n');
            std::fs::write(&out, all).unwrap();
        };
        log(format!("start restore={:?}", restart.as_ref().map(|r| (r.restore, r.software, r.crashed.len()))));
        match (mode.as_str(), restart) {
            ("report_exit" | "report_abort" | "read_report", _) => {
                use solidcraft_engine::crash;
                let crashes = dir.join("crashes");
                let reports = crash::install(crashes.clone(), crash::Build::default());
                if reports.is_empty() && mode != "read_report" {
                    crash::phase(crash::RUNNING);
                    if mode == "report_abort" {
                        std::process::abort();
                    }
                    std::process::exit(42);
                }
                for summary in reports {
                    let report = crash::read(&crashes, &summary.id).unwrap();
                    log(format!("{} {}", report["exit_status"], summary.message));
                }
                crash::end_session();
            }
            ("clean", _) => std::process::exit(0),
            ("fail", _) => std::process::exit(2),
            ("leave", _) => {
                leaving();
                std::process::abort();
            }
            ("crash", _) => std::process::abort(),
            ("crash_with_edit", None) => {
                let recovery = dir.join("recovery");
                let saved = dir.join("bracket.sc");
                let mut session = solidcraft_engine_app::session();
                session.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10})).unwrap();
                session.execute("file.save", &serde_json::json!({"path": saved})).unwrap();
                session.execute("solid.box", &serde_json::json!({"length": 5, "width": 5, "height": 30})).unwrap();
                let mut saver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
                saver.save(&session).unwrap();
                let other = dir.join("other.sc");
                solidcraft_engine_app::session().execute("file.save", &serde_json::json!({"path": other})).unwrap();
                let files = vec![saved.to_string_lossy().into_owned(), other.to_string_lossy().into_owned()];
                solidcraft_engine::recovery::record_open_designs(
                    &recovery,
                    &solidcraft_engine::recovery::OpenDesigns { files, ..Default::default() },
                )
                .unwrap();
                // The process dies holding the entry's lock, as a crash does.
                std::mem::forget(saver);
                std::process::abort();
            }
            ("crash_with_edit", Some(restart)) => {
                let recovery = dir.join("recovery");
                let Reopen { files, behind, .. } = files_to_reopen(&recovery, &restart.crashed, &[]);
                let recovered: Vec<_> = solidcraft_engine::recovery::orphans(&recovery)
                    .into_iter()
                    .filter(|e| restart.crashed.iter().any(|r| r.wrote(&e.id)))
                    .map(|e| solidcraft_engine::recovery::load(&recovery, &e.id).unwrap().0.features.len())
                    .collect();
                let names: Vec<_> = files.iter().map(|f| Path::new(f).file_name().unwrap().to_string_lossy().into_owned()).collect();
                log(format!("reopen {names:?} recovered {recovered:?} behind {behind:?}"));
                std::process::exit(0);
            }
            // An app that takes longer to close after a stop signal than the watchdog waits
            // before passing the signal on (saving recovery copies on a slow disk, a busy window).
            #[cfg(all(unix, not(target_os = "macos")))]
            ("slow_quit", _) => {
                use solidcraft_engine::crash;
                let _ = crash::install(dir.join("crashes"), crash::Build::default());
                crash::phase(crash::RUNNING);
                let (woke, wait) = std::sync::mpsc::channel();
                crate::system_quit::install(move || {
                    let _ = woke.send(());
                })
                .unwrap();
                log("ready".into());
                wait.recv_timeout(std::time::Duration::from_secs(30)).expect("the stop reaches the app");
                std::thread::sleep(PASS_ON_AFTER * 3);
                leaving();
                crash::end_session();
                log("closed".into());
                std::process::exit(0);
            }
            // An app whose window thread is stuck: a stop signal starts its close, which never
            // finishes; only a second one ends it.
            #[cfg(all(unix, not(target_os = "macos")))]
            ("stuck_quit", _) => {
                let (woke, wait) = std::sync::mpsc::channel();
                crate::system_quit::install(move || {
                    let _ = woke.send(());
                })
                .unwrap();
                log("ready".into());
                wait.recv_timeout(std::time::Duration::from_secs(30)).expect("the stop reaches the app");
                log("stuck".into());
                std::thread::sleep(std::time::Duration::from_secs(30));
                log("still running".into());
                std::process::exit(0);
            }
            _ => panic!("unknown mode {mode}"),
        }
    }

    /// Runs the watchdog over the fake app in `mode`; returns its exit code, the app's log and the
    /// number of starts. What the fake app needs goes to it in its environment, not this process's.
    fn watch(tag: &str, mode: &str, stop: &std::sync::Arc<Stop>) -> (Option<i32>, Vec<String>, usize) {
        let dir = std::env::temp_dir().join(format!("solidcraft-watchdog-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let mut starts = 0;
        let crashes = dir.join("crashes");
        let env =
            [(TEST_ENV, OsString::from(mode)), (TEST_DIR, dir.clone().into_os_string()), ("SOLIDCRAFT_CRASH_DIR", crashes.clone().into_os_string())];
        let code = run(&exe, &args(), &env, Some(&crashes), stop, |_| starts += 1);
        let log = std::fs::read_to_string(dir.join("out.txt")).unwrap_or_default().lines().map(str::to_string).collect();
        (code, log, starts)
    }

    fn stop() -> std::sync::Arc<Stop> {
        std::sync::Arc::new(Stop::default())
    }

    #[test]
    fn a_crash_starts_the_app_again_into_its_designs() {
        solidcraft_engine_app::install();
        let (code, log, starts) = watch("restore", "crash_with_edit", &stop());
        assert_eq!(code, Some(0), "{log:?}");
        assert_eq!(starts, 2, "{log:?}");
        assert_eq!(log[0], "start restore=None", "{log:?}");
        assert_eq!(log[1], "start restore=Some((true, false, 1))", "{log:?}");
        // The saved file with unsaved changes comes back as its copy (two boxes), not as saved;
        // the file with nothing unsaved is opened as it is.
        assert_eq!(log[2], r#"reopen ["other.sc"] recovered [2] behind Some(0)"#, "{log:?}");
    }

    /// Ctrl+C in a terminal reaches the app and the watchdog. The app closes as a forced quit
    /// does, and that can take longer than the watchdog waits: the watchdog must not pass the
    /// same stop on as a second signal, which would kill the closing app and be reported as an
    /// unclean exit (#34232).
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_ctrl_c_that_reaches_app_and_watchdog_lets_a_slow_close_finish() {
        let quit = stop();
        let watcher = {
            let quit = quit.clone();
            std::thread::spawn(move || watch("slow-quit", "slow_quit", &quit))
        };
        let dir = std::env::temp_dir().join(format!("solidcraft-watchdog-slow-quit-{}", std::process::id()));
        let ready = || std::fs::read_to_string(dir.join("out.txt")).is_ok_and(|l| l.contains("ready"));
        for _ in 0..600 {
            if ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ready(), "the fake app started");
        let pid = quit.child.lock().unwrap().as_ref().unwrap().0;
        let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
        rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();
        quit.received(signal_hook::consts::SIGINT);
        let (code, log, starts) = watcher.join().unwrap();
        assert_eq!((code, starts), (Some(0), 1), "{log:?}");
        assert_eq!(log.last().map(String::as_str), Some("closed"), "{log:?}");
        // The next launch has no unclean exit to report.
        let env = [(TEST_ENV, OsString::from("read_report")), (TEST_DIR, dir.clone().into_os_string())];
        let code = run(&std::env::current_exe().unwrap(), &args(), &env, Some(&dir.join("crashes")), &stop(), |_| {});
        assert_eq!(code, Some(0));
        let log = std::fs::read_to_string(dir.join("out.txt")).unwrap();
        assert_eq!(log.lines().last(), Some("start restore=None"), "{log}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stop that reached only the app (a SIGTERM to its process), and later another that
    /// reaches only the watchdog while the app is stuck closing: that one is a stop of its own and
    /// goes on, ending the app, as before #34232 (review of #34260).
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_later_stop_to_the_watchdog_alone_reaches_a_stuck_app() {
        let quit = stop();
        let watcher = {
            let quit = quit.clone();
            std::thread::spawn(move || watch("stuck-quit", "stuck_quit", &quit))
        };
        let dir = std::env::temp_dir().join(format!("solidcraft-watchdog-stuck-quit-{}", std::process::id()));
        let logged = |what: &str| std::fs::read_to_string(dir.join("out.txt")).is_ok_and(|l| l.lines().any(|l| l == what));
        let wait_for = |what: &str| {
            for _ in 0..600 {
                if logged(what) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            false
        };
        assert!(wait_for("ready"), "the fake app started");
        let pid = quit.child.lock().unwrap().as_ref().unwrap().0;
        let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
        assert!(wait_for("stuck"), "the stop reached the app");
        // Well apart from the app's stop: this one is another.
        std::thread::sleep(SAME_STOP_WITHIN + std::time::Duration::from_millis(500));
        quit.received(signal_hook::consts::SIGTERM);
        let (code, log, starts) = watcher.join().unwrap();
        assert_eq!(starts, 1, "{log:?}");
        assert!(!log.iter().any(|l| l == "still running"), "the stop went on to the stuck app: {log:?}");
        assert!(matches!(code, Some(c) if c != 0), "{code:?} {log:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The watchdog's stop is the app's own when the app noted one about when it did, a little
    /// before or any time after; not when the app's last one was well before.
    #[test]
    fn a_stop_is_the_apps_own_only_near_the_watchdogs() {
        let within = u64::try_from(SAME_STOP_WITHIN.as_millis()).unwrap();
        let received = 1_000_000;
        assert!(!same_stop(None, received), "the app got no stop");
        assert!(same_stop(Some(received), received), "one group signal");
        assert!(same_stop(Some(received - within), received), "the app's thread woke first");
        assert!(same_stop(Some(received + 300), received), "the watchdog's thread woke first");
        assert!(!same_stop(Some(received - within - 1), received), "an earlier stop to the app alone");
        assert!(!same_stop(Some(0), received));
        assert!(same_stop(Some(u64::MAX), received));
    }

    #[test]
    fn a_clean_exit_or_an_error_is_not_started_again() {
        let (code, log, starts) = watch("clean", "clean", &stop());
        assert_eq!((code, starts), (Some(0), 1), "{log:?}");
        let (code, log, starts) = watch("fail", "fail", &stop());
        assert_eq!((code, starts), (Some(2), 1), "{log:?}");
        // A run that said it was leaving (a quit under way, or a lost graphics device that started
        // its own successor) crashing as it goes.
        let (code, log, starts) = watch("leave", "leave", &stop());
        assert_eq!(starts, 1, "{log:?}");
        assert!(matches!(code, Some(c) if c != 0), "{code:?}");
    }

    #[test]
    fn the_next_launch_reports_the_supervised_childs_exit_status() {
        let (code, _, starts) = watch("report-exit", "report_exit", &stop());
        assert_eq!((code, starts), (Some(42), 1));
        // An ordinary nonzero exit does not restart. The next manual launch still gets the status.
        let dir = std::env::temp_dir().join(format!("solidcraft-watchdog-report-exit-{}", std::process::id()));
        let env = [(TEST_ENV, OsString::from("read_report")), (TEST_DIR, dir.clone().into_os_string())];
        let exe = std::env::current_exe().unwrap();
        let code = run(&exe, &args(), &env, Some(&dir.join("crashes")), &stop(), |_| {});
        assert_eq!(code, Some(0));
        let log = std::fs::read_to_string(dir.join("out.txt")).unwrap();
        assert!(log.contains(r#"{"code":42}"#) && log.contains("exit code 42"), "{log}");

        #[cfg(unix)]
        {
            let (code, log, starts) = watch("report-abort", "report_abort", &stop());
            assert_eq!((code, starts), (Some(0), 2));
            let sig = signal_hook::consts::SIGABRT;
            assert!(log.iter().any(|l| l.contains(&format!(r#"{{"signal":{sig}}}"#)) && l.contains(&format!("signal {sig}"))), "{log:?}");
        }
    }

    #[test]
    fn a_crash_loop_stops_after_the_limit() {
        let (code, log, starts) = watch("loop", "crash", &stop());
        assert_eq!(starts, MAX_CRASHES + 1, "{log:?}");
        assert!(matches!(code, Some(c) if c != 0), "{code:?}");
        // Into the designs, then on the software renderer (the cause is unknown here), then a
        // normal start that offers them; after that it stops. Each restart names every run that
        // crashed so far, so a restart that crashes hands the designs on.
        let restores: Vec<&str> = log.iter().map(|l| l.split(" restore=").nth(1).unwrap()).collect();
        assert_eq!(restores, ["None", "Some((true, false, 1))", "Some((true, true, 2))", "Some((false, true, 3))"]);
    }

    #[test]
    fn a_stop_request_is_never_started_again() {
        let stop = stop();
        stop.requested.store(true, std::sync::atomic::Ordering::SeqCst);
        let (code, log, starts) = watch("stop", "crash", &stop);
        assert_eq!(starts, 1, "{log:?}");
        assert!(matches!(code, Some(c) if c != 0));
    }

    /// One stop that reaches the watchdog twice (from its signal and from the start it came
    /// during) goes on once; a second stop goes on again.
    #[test]
    fn a_stop_goes_on_once_and_another_stop_again() {
        let stop = stop();
        assert!(stop.first_pass(10, 1));
        assert!(!stop.first_pass(10, 1), "the same stop, the other way");
        assert!(stop.first_pass(10, 2), "a second stop for a stuck app");
        assert!(stop.first_pass(11, 2), "the same stop for a new start");
    }

    #[test]
    fn exits_are_told_apart() {
        assert_eq!(classify_code(0), Exit::Plain(0));
        assert_eq!(classify_code(1), Exit::Plain(1), "Task Manager's End task");
        assert!(matches!(classify_code(101), Exit::Crash(..)), "a panic out of main");
        let code = |bits: u32| bits as i32;
        assert_eq!(matches!(classify_code(code(0xC000_0005)), Exit::Crash(..)), cfg!(windows), "an access violation");
        assert_eq!(matches!(classify_code(code(0xC000_0409)), Exit::Crash(..)), cfg!(windows), "Rust's abort on Windows");
        for plain in [0xC000_013A, 0xCFFF_FFFF, 0xC000_0135, 0xC000_0142, 0xFFFF_FFFF] {
            assert_eq!(classify_code(code(plain)), Exit::Plain(code(plain)), "0x{plain:08x}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            let signal = |s: i32| std::process::ExitStatus::from_raw(s);
            assert!(matches!(classify(&signal(signal_hook::consts::SIGSEGV)), Exit::Crash(..)));
            assert!(matches!(classify(&signal(signal_hook::consts::SIGABRT)), Exit::Crash(..)));
            assert_eq!(classify(&signal(signal_hook::consts::SIGKILL)), Exit::Plain(137), "kill -9");
            assert_eq!(classify(&signal(signal_hook::consts::SIGTERM)), Exit::Plain(143), "a shutdown");
        }
    }

    #[test]
    fn repeats_go_to_software_then_stop() {
        let now = 10_000;
        assert_eq!(next(&[now], now, None, false), Next::Restore { software: false });
        assert_eq!(next(&[now - 60, now], now, None, false), Next::Restore { software: true });
        assert_eq!(next(&[now - 60, now], now, Some(true), false), Next::Restore { software: true });
        // A crash known to be outside the graphics keeps the GPU.
        assert_eq!(next(&[now - 60, now], now, Some(false), false), Next::Restore { software: false });
        assert_eq!(next(&[now - 120, now - 60, now], now, Some(false), false), Next::Offer { software: false });
        assert_eq!(next(&[now - 180, now - 120, now - 60, now], now, None, false), Next::Stop);
        // Crashes long ago don't count.
        assert_eq!(next(&[now - WINDOW_SECS - 1, now], now, None, false), Next::Restore { software: false });
        // The clock moved back after the first crash: it still counts.
        assert_eq!(next(&[now + 120, now], now, None, false), Next::Restore { software: true });
        // Software stays on once chosen.
        assert_eq!(next(&[now], now, None, true), Next::Restore { software: true });
    }

    /// #45876: Vulkan's software renderer can fail to present to an NVIDIA X11 display. After that
    /// crash, the next software retry starts with Mesa's OpenGL driver instead of crashing again.
    #[test]
    fn a_crashed_software_renderer_retries_with_mesa_opengl() {
        let now = now_secs();
        let run = Run { pid: 1, from: now, to: now };
        let first = after_crash(run, None, None).unwrap();
        assert!(!first.software_failed);
        let second = after_crash(run, Some(&first), None).unwrap();
        assert!(second.software);
        assert!(!second.software_failed, "the first software retry keeps Vulkan");
        let third = after_crash(run, Some(&second), None).unwrap();
        assert!(third.software && third.software_failed);

        #[cfg(target_os = "linux")]
        {
            let token = Token::create(None).unwrap();
            let mesa = Path::new("/mesa/50_mesa.json");
            let build = |restart: &Restart, backend_override| {
                let command = command_with_mesa(Path::new("solidcraft"), &[], &token, Some(restart), Some(mesa), backend_override);
                command
                    .get_envs()
                    .map(|(name, value)| (name.to_os_string(), value.map(std::ffi::OsStr::to_os_string)))
                    .collect::<std::collections::HashMap<_, _>>()
            };
            let first_retry = build(&second, false);
            assert!(!first_retry.contains_key(std::ffi::OsStr::new(crate::startup::WGPU_BACKEND_ENV)));
            let mesa_retry = build(&third, false);
            assert_eq!(
                mesa_retry.get(std::ffi::OsStr::new(crate::startup::WGPU_BACKEND_ENV)).and_then(Option::as_deref),
                Some(std::ffi::OsStr::new("gl"))
            );
            assert_eq!(mesa_retry.get(std::ffi::OsStr::new("LIBGL_ALWAYS_SOFTWARE")).and_then(Option::as_deref), Some(std::ffi::OsStr::new("1")));
            assert_eq!(
                mesa_retry.get(std::ffi::OsStr::new("__EGL_VENDOR_LIBRARY_FILENAMES")).and_then(Option::as_deref),
                Some(std::ffi::OsStr::new("/mesa/50_mesa.json"))
            );
            assert_eq!(
                mesa_retry.get(std::ffi::OsStr::new(crate::startup::SOFTWARE_GL_ENV)).and_then(Option::as_deref),
                Some(std::ffi::OsStr::new("1"))
            );
            let explicit = build(&third, true);
            assert!(!explicit.contains_key(std::ffi::OsStr::new(crate::startup::WGPU_BACKEND_ENV)));
            assert!(!explicit.contains_key(std::ffi::OsStr::new(crate::startup::SOFTWARE_GL_ENV)));
            let non_graphics = Restart { software_failed: false, ..third.clone() };
            assert!(!build(&non_graphics, false).contains_key(std::ffi::OsStr::new(crate::startup::WGPU_BACKEND_ENV)));
            token.remove();
        }
    }

    #[test]
    fn only_launches_that_open_the_app_are_watched() {
        let a = |s: &[&str]| s.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(wanted(&a(&[]), None, false));
        assert!(wanted(&a(&["part.sc"]), None, false));
        assert!(!wanted(&a(&["--version"]), None, false));
        assert!(!wanted(&a(&[WATCH_ARG]), Some("1"), false));
        assert!(!wanted(&a(&["--control", "4000"]), None, false));
        assert!(!wanted(&a(&[]), None, true));
        assert!(wanted(&a(&["--control", "4000"]), Some("1"), false));
        assert!(!wanted(&a(&[]), Some("0"), false));
    }

    #[test]
    fn a_token_is_claimed_once() {
        let run = Run { pid: 7, from: 1, to: 2 };
        let token =
            Token::create(Some(&Restart { crashed: vec![run], restore: true, software: false, graphics: None, ..Default::default() })).unwrap();
        let claimed = (claim_from(token.0.clone()), claim_from(token.0.clone()));
        assert_eq!(claimed.0.flatten().map(|r| r.crashed), Some(vec![run]));
        assert_eq!(claimed.1, None, "a later start that inherited the variable is not supervised");
    }

    /// Process ids repeat: what an earlier run with the same id left is not this run's.
    #[test]
    fn a_run_is_its_process_id_and_its_time() {
        let run = Run { pid: 2, from: 1_000, to: 2_000 };
        assert!(run.wrote("1500-2-0"));
        assert!(!run.wrote("900-2-0"), "an earlier run with the same process id");
        assert!(!run.wrote("999-2-0"), "not even the second before the start");
        assert!(run.wrote("1000-2-0") && run.wrote("2001-2-0"));
        assert!(!run.wrote("1500-3-0"));
        assert!(!run.wrote("1500-2"));
    }

    /// A record that names a file no longer there can't back "nothing was lost"; no record at all
    /// says so, so the launch's own files are opened instead.
    #[test]
    fn a_reopen_knows_what_its_record_lacks() {
        let dir = std::env::temp_dir().join(format!("solidcraft-watchdog-reopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let here = dir.join("here.sc");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&here, b"x").unwrap();
        let all = Run { pid: std::process::id(), from: 0, to: u64::MAX };
        assert_eq!(files_to_reopen(&dir, &[all], &[]), Reopen { files: vec![], behind: None, recorded: false });
        let files = vec![here.to_string_lossy().into_owned(), dir.join("moved.sc").to_string_lossy().into_owned()];
        solidcraft_engine::recovery::record_open_designs(&dir, &solidcraft_engine::recovery::OpenDesigns { files, ..Default::default() }).unwrap();
        let reopen = files_to_reopen(&dir, &[all], &[]);
        assert_eq!(reopen, Reopen { files: vec![here.to_string_lossy().into_owned()], behind: None, recorded: true });
        // A design that stopped a start while being reopened is left out.
        assert!(files_to_reopen(&dir, &[all], &[here.to_string_lossy().into_owned()]).files.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_note_says_what_was_lost() {
        let run = Run { pid: 1, from: 1, to: 2 };
        let restart = Restart { crashed: vec![run], restore: true, software: false, graphics: Some(true), ..Default::default() };
        let nothing = solidcraft_engine::crash::DeadSession { complete: true, ..Default::default() };
        assert_eq!(note(&restart, Some(0), Some(&nothing)), "SolidCraft restarted after a graphics driver crash; nothing was lost.");
        // A copy behind (another tab's still being written), or no record: not "nothing".
        assert!(note(&restart, Some(1), Some(&nothing)).contains("may miss the last changes"));
        assert!(note(&restart, None, Some(&nothing)).contains("may miss the last changes"));
        let two = solidcraft_engine::crash::DeadSession { complete: true, changes_since_copy: 2, ..Default::default() };
        assert!(note(&restart, Some(0), Some(&two)).contains("the last 2 changes before the crash may not be in them"));
        assert!(note(&restart, Some(0), None).contains("may miss the last changes"));
        let software = Restart { software: true, graphics: None, ..restart.clone() };
        let text = note(&software, Some(0), Some(&nothing));
        assert!(text.starts_with("SolidCraft restarted after a crash; nothing was lost."), "{text}");
        assert!(text.contains("software rendering"), "{text}");
        let offer = Restart { restore: false, crashed: vec![run; 3], ..restart };
        assert!(note(&offer, None, None).contains("crashed 3 times within 10 minutes"));
    }

    #[test]
    fn the_macos_helper_gets_what_it_watches() {
        let watch = Watch { pid: 3, from: 4, args: vec!["a.sc".into()], ..Default::default() };
        let back: Watch = serde_json::from_str(&serde_json::to_string(&watch).unwrap()).unwrap();
        assert_eq!((back.pid, back.from, back.args), (3, 4, vec![OsString::from("a.sc")]));
        let _ = WATCH_ENV;
    }
}
