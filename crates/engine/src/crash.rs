//! Crash reports: enough to reproduce a crash and fix it, without slowing the app down or
//! filling the disk (docs/crash-reports.md).
//!
//! - **Panics** are caught by a hook. One inside a command becomes a report with the design as
//!   it was before the command and the command itself, so `solidcraft-cli run replay.json --in
//!   design.sc` reproduces it. Panics the vendored kernel raises (and
//!   `solidcraft_kernel::guard` turns into errors) are reported the same way, marked recovered.
//!   A panic on a Rayon worker does not see this thread's command scope. While a command is
//!   running it is held and reported with that command when the command ends. It is marked
//!   recovered when that worker was inside `guard`, or when the command failed with a kernel
//!   error because the guard on the calling thread caught the panic. Outside any command it is
//!   written at once, as before.
//! - **Crashes no hook sees** (an abort, a stack overflow, a segfault, the process being killed)
//!   are found at the next start: every running app keeps a small, locked command journal; a
//!   journal nobody holds any more belongs to an app that died. Its report carries the design
//!   from the last autosave (or the saved file) and the commands run since, ending with the one
//!   in flight. Work on a copy keeps its commands separately from the design's recovery journal.
//! - **Cost**: nothing until [`install`] is called (tests, the CLI and the web build never do);
//!   after that, two small unbuffered appends per top-level command of the app's own design, and
//!   work only when something panics.
//! - **Bounded**: the same crash (its signature: place + message, digits ignored) is counted, not
//!   written again; at most [`MAX_NEW_PER_SESSION`] new reports per run, [`MAX_REPORTS`]
//!   reports, [`MAX_TOTAL_BYTES`] on disk, nothing older than [`MAX_AGE_DAYS`] days.
//!
//! - **Startup steps** ([`phase`]): the journal keeps the step the app is in while it gets its
//!   window and graphics device up, so a crash inside a graphics driver still says where it
//!   happened, and the renderer ([`set_environment`]) once it is known.
//! - **Native crashes** (Windows, macOS): the app's exception filter or signal handler writes what
//!   it caught (exception code or signal, faulting module and offset, on macOS a walk up the stack)
//!   and on Windows a minidump next to the journal ([`native_paths`]); the next start puts them
//!   into the unclean exit's report.
//!
//! - **Lost graphics devices** ([`device_lost`]): the app closes and starts again by itself, and
//!   the run that lost its device writes a `device_lost` report first, so the next start offers it.
//!
//! Reports are folders `crashes/<time>-<signature>/` holding `report.json`, and when known
//! `design.sc` (`design.solidcraft` in reports from earlier releases), `replay.json` and `minidump.dmp`. Nothing is ever sent anywhere.

use std::backtrace::Backtrace;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use solidcraft_doc::{Document, drawing};

use crate::Session;
use crate::io::civil;

/// Reports kept (the oldest, and recovered kernel panics, go first).
pub const MAX_REPORTS: usize = 20;
/// Bytes all reports may take together.
pub const MAX_TOTAL_BYTES: u64 = 50 << 20;
/// Reports older than this are deleted.
pub const MAX_AGE_DAYS: u64 = 90;
/// New reports one run of the app may write (repeats are only counted).
pub const MAX_NEW_PER_SESSION: usize = 5;
/// A design bigger than this is not copied into a report.
pub const MAX_DESIGN_BYTES: usize = 10 << 20;
/// A journal stops recording commands at this size (until the next autosave restarts it).
const MAX_JOURNAL_BYTES: u64 = 512 << 10;
/// Command parameters recorded per command.
const MAX_PARAMS_BYTES: usize = 4 << 10;
/// Recent commands shown in a report.
const RECENT: usize = 32;
const MAX_FRAMES: usize = 60;
const MAX_MESSAGE: usize = 2000;
/// The report format.
pub const FORMAT: &str = "solidcraft-crash/1";

/// What the app is (shown in every report).
#[derive(Clone, Debug, Default)]
pub struct Build {
    pub version: &'static str,
    pub commit: &'static str,
    pub built: &'static str,
}

/// One report, as listed (and as `diagnostics.crash_reports` describes it, #10909).
#[derive(Clone, Debug, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub struct Summary {
    /// The report's id, which `diagnostics.crash_report` reads.
    pub id: String,
    /// `command_panic`, `panic`, `kernel_panic_recovered`, `unclean_exit`, `device_lost` or
    /// `device_lost_recovered`.
    pub kind: String,
    /// When the report was first recorded (UTC). Unclean exits are recorded at a later launch,
    /// which may be days after the session ended, rather than at the exact exit time.
    pub time: String,
    /// The internal error's message.
    pub message: String,
    /// The command running when it happened, if one was.
    pub command: Option<String>,
    /// Times it happened.
    pub count: u64,
    /// The version of SolidCraft it happened in.
    pub version: String,
    /// The report's folder.
    pub path: String,
    /// `replay.json` and the design (`design.sc`) are there: the crash can be replayed.
    pub replayable: bool,
    /// The renderer of the run that crashed, as it recorded it ([`set_environment`]), if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renderer: Option<String>,
    /// The graphics failed ([`graphics_failure`]): the device was lost, the run died in a graphics
    /// startup step, or the native crash was in a graphics driver.
    #[serde(default)]
    pub graphics_failure: bool,
}

struct State {
    dir: PathBuf,
    build: Build,
    /// Renderer, GPU and the like (set by the UI).
    environment: Mutex<String>,
    journal: Mutex<Journal>,
    /// Signatures already reported (this run's count; the report's folder name).
    known: Mutex<HashMap<u64, (u64, String)>>,
    written: AtomicUsize,
    started: u64,
    /// When the app started, in milliseconds (for how far into the start a step came).
    started_ms: u64,
}

/// The startup step that ends startup: the app is up and drawing.
pub const RUNNING: &str = "running";

static STATE: OnceLock<State> = OnceLock::new();
/// The hook is writing a report (a panic inside it must not write another).
static IN_HOOK: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The crash trace for the copy is already held by the outer operation on this thread.
    static COMPUTING_COPY: Cell<bool> = const { Cell::new(false) };
    /// Commands running on this thread (their panics are reported when the outermost ends).
    static IN_COMMAND: Cell<u32> = const { Cell::new(0) };
    /// Panics caught inside the running command, waiting for it to end.
    static PENDING: RefCell<Vec<Panic>> = const { RefCell::new(Vec::new()) };
    /// The running command, or one it ran, failed with an internal error the kernel caught.
    static KERNEL_CAUGHT: Cell<bool> = const { Cell::new(false) };
    /// Which panic messages the running [`expected`] call catches and handles.
    static EXPECTED: Cell<Option<fn(&str) -> bool>> = const { Cell::new(None) };
}

/// A command on this thread failed with an internal error the kernel caught (`guard`, or a
/// solidcore call): a panic a Rayon worker raised for it was caught too ([`command_done`]).
pub(crate) fn kernel_caught() {
    if enabled() {
        KERNEL_CAUGHT.with(|c| c.set(true));
    }
}

/// Command scopes open on any thread, and panics from Rayon workers while one is open.
///
/// The count and the queue share one lock: a worker's hook either queues the panic or sees that
/// the command has already ended, and [`command_done`] cannot take the queue in between.
struct PoolPanics {
    /// Command scopes ([`Scope`]) open on any thread.
    commands: u32,
    /// Pool-worker panics held for the command that ends last (at most 8).
    pending: Vec<Panic>,
}

/// The one [`PoolPanics`] for the process.
static POOL_PANICS: Mutex<PoolPanics> = Mutex::new(PoolPanics { commands: 0, pending: Vec::new() });

/// Run `f` with [`POOL_PANICS`] locked. A poisoned lock is used as it is: this runs inside the
/// panic hook, which must not panic again.
fn with_pool_panics<T>(f: impl FnOnce(&mut PoolPanics) -> T) -> T {
    let mut gate = match POOL_PANICS.lock() {
        Ok(gate) => gate,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut gate)
}

/// Crash reporting is on in this process.
pub fn enabled() -> bool {
    STATE.get().is_some()
}

/// The crash folder, next to the recovery folder. `SOLIDCRAFT_CRASH_DIR` overrides it.
pub fn default_dir() -> Option<PathBuf> {
    if let Some(s) = STATE.get() {
        return Some(s.dir.clone());
    }
    // Tests never touch the user's real crash folder.
    if cfg!(test) {
        return Some(std::env::temp_dir().join(format!("solidcraft-test-crashes-{}", std::process::id())));
    }
    if let Some(d) = solidcraft_geom::env::var_os("CRASH_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    crate::recovery::default_dir().and_then(|d| d.parent().map(|p| p.join("crashes")))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `2026-10-12T14:03:22Z`.
pub fn utc(secs: u64) -> String {
    let (y, m, d, h, mi, s) = civil(secs);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn stamp(secs: u64) -> String {
    let (y, m, d, h, mi, s) = civil(secs);
    format!("{y:04}{m:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// A crash's identity: where it happened and what it said, numbers ignored (ids and sizes vary).
pub fn signature(location: &str, message: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    for b in location.bytes() {
        eat(b);
    }
    eat(b'|');
    let mut digit = false;
    for b in message.bytes().take(300) {
        if b.is_ascii_digit() {
            if !digit {
                eat(b'#');
            }
            digit = true;
        } else {
            digit = false;
            eat(b);
        }
    }
    h
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn limited(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut end = n;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes)", s.get(..end).unwrap_or_default(), s.len())
}

/// The parameters of a command as a journal keeps them: not where they are long or hold a welder's certificate.
fn kept_params(params: &Value) -> Option<String> {
    bounded_json(params, MAX_PARAMS_BYTES).filter(|text| !crate::old_certificates::quoted_in(text))
}

/// Serialise `v`, giving up past `limit` bytes.
fn bounded_json(v: &Value, limit: usize) -> Option<String> {
    struct W(Vec<u8>, usize);
    impl Write for W {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if self.0.len() + b.len() > self.1 {
                return Err(std::io::Error::other("too long"));
            }
            self.0.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut w = W(Vec::new(), limit);
    serde_json::to_writer(&mut w, v).ok()?;
    String::from_utf8(w.0).ok()
}

// ---------------------------------------------------------------------------------------------
// Panics

/// What a panic said.
#[derive(Clone, Debug)]
struct Panic {
    message: String,
    location: String,
    thread: String,
    backtrace: Vec<String>,
    recovered: bool,
    /// The panic ran on a Rayon worker. That thread is not inside [`solidcraft_kernel::guard`],
    /// so `recovered` is decided when the command ends.
    on_pool: bool,
    signature: u64,
}

/// A backtrace as frames `symbol (file:line)`, without the panic machinery, the user's home
/// folder or the toolchain's hash.
fn frames(bt: &str) -> Vec<String> {
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for line in bt.lines() {
        let t = line.trim();
        if let Some(at) = t.strip_prefix("at ") {
            let mut at = at.to_string();
            if !home.is_empty() {
                at = at.replace(&home, "~");
            }
            if let Some(i) = at.find("/rustc/")
                && let Some(j) = at.get(i + 7..).and_then(|r| r.find('/'))
            {
                at = format!("rustc{}", at.get(i + 7 + j..).unwrap_or_default());
            }
            if let Some(last) = out.last_mut()
                && !last.ends_with(')')
            {
                last.push_str(&format!(" ({at})"));
            }
        } else if let Some((n, sym)) = t.split_once(": ")
            && n.chars().all(|c| c.is_ascii_digit())
        {
            out.push(sym.to_string());
        }
    }
    clean(out)
}

/// Drops the hook and the panic machinery on top (everything up to where the panic began),
/// everything below the thread's start, and the standard library's own frames between.
fn clean(out: Vec<String>) -> Vec<String> {
    let entry = ["panicking::begin_panic", "panic::panic_any", "rust_begin_unwind", "core::panicking::", "__rust_end_short_backtrace"];
    let skip = out.iter().take(40).rposition(|f| entry.iter().any(|e| f.contains(e))).map_or(0, |i| i + 1);
    let mut v: Vec<String> = out.into_iter().skip(skip).collect();
    if let Some(end) = v.iter().position(|f| f.contains("__rust_begin_short_backtrace")) {
        v.truncate(end);
    }
    v.retain(|f| !f.contains("(rustc/"));
    v.truncate(MAX_FRAMES);
    v
}

/// This run's backtrace as frames: named from the app bundle's symbol index when it carries one
/// ([`crate::crash_symbols`], the stripped release app), else from the running binary's own
/// symbol table, as a development build has.
fn backtrace_frames() -> Vec<String> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(frames) = crate::crash_symbols::frames() {
        return clean(frames);
    }
    frames(&Backtrace::force_capture().to_string())
}

/// Install the panic hook and start this run's journal; reports the runs that crashed without a
/// report (unclean exits). Returns the reports written since the last time this was called,
/// newest first, for the app to tell the user about. Call once, early.
pub fn install(dir: PathBuf, build: Build) -> Vec<Summary> {
    let _ = fs::create_dir_all(dir.join("sessions"));
    let started = now();
    let started_ms = now_ms();
    for path in dead_journals(&dir) {
        unclean_exit(&dir, &build, &path);
        let _ = fs::remove_file(&path);
    }
    remove_stray_crash_files(&dir);
    prune(&dir, started);
    // Reports the user has been told about (by id).
    let seen_file = dir.join(".seen");
    let mut seen = String::new();
    if let Ok(f) = File::open(&seen_file) {
        let _ = f.take(64 << 10).read_to_string(&mut seen);
    }
    let all = list(&dir);
    let fresh: Vec<Summary> = all.iter().filter(|s| !seen.lines().any(|l| l == s.id)).cloned().collect();
    let _ = fs::write(&seen_file, all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join("\n"));
    let known = all.into_iter().filter_map(|s| sig_of(&s.id).map(|sig| (sig, (0, s.id)))).collect();
    let journal = Journal::open(&dir, &build, started);
    match STATE.set(State {
        dir,
        build,
        environment: Mutex::new(String::new()),
        journal: Mutex::new(journal),
        known: Mutex::new(known),
        written: AtomicUsize::new(0),
        started,
        started_ms,
    }) {
        Ok(()) => {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if !hook(info) {
                    previous(info);
                }
            }));
        }
        Err(state) => {
            // The journal was already installed in this process: the one just opened is an
            // orphan nobody holds, and the next start must not call it an unclean exit.
            if let Ok(mut j) = state.journal.lock()
                && let Some(path) = j.path.take()
            {
                j.file = None;
                let _ = fs::remove_file(path);
            }
        }
    }
    fresh
}

/// Tell reports about the renderer, GPU and window (one short line).
pub fn set_environment(text: &str) {
    if let Some(s) = STATE.get()
        && let Ok(mut e) = s.environment.lock()
    {
        *e = limited(text, 500);
        if let Ok(mut j) = s.journal.lock() {
            let line = json!({ "environment": *e }).to_string();
            j.write(&line);
            j.environment = Some(line);
        }
    }
}

/// The app is about to start a step of getting up (`"window"`, `"device creation"`, …; [`RUNNING`]
/// once it draws): the journal keeps the latest, so a crash nothing catches (inside a graphics
/// driver, say) is still reported with the step it happened in.
pub fn phase(step: &str) {
    let Some(s) = STATE.get() else { return };
    if let Ok(mut j) = s.journal.lock() {
        if j.phase_step.as_deref() == Some(step) {
            return;
        }
        let line = json!({ "phase": limited(step, 200), "ms": now_ms().saturating_sub(s.started_ms) }).to_string();
        j.write(&line);
        j.phase = Some(line);
        j.phase_step = Some(step.to_string());
        j.running |= step == RUNNING;
    }
}

/// The window has been in one frame for `ms` milliseconds, doing `what` (#29140): a line in the
/// journal while the frame runs, so a window closed because it stopped responding is reported
/// at the next start with what it was doing. `None`: that frame ended after `ms`.
pub fn window_stuck(what: Option<&str>, ms: u64) {
    let Some(s) = STATE.get() else { return };
    if let Ok(mut j) = s.journal.lock() {
        j.record(&json!({ "stuck": what.map(|w| limited(w, 300)), "ms": ms }));
    }
}

/// A step of getting a window's graphics up (egui-wgpu's `window surface`, `surface configure`,
/// …): the [`phase`] until the app is [`RUNNING`], ignored after. A window opened later (the
/// agent chat on its own, say) goes through the same steps, and must not make a crash an hour
/// later read as a crash during startup (#8776).
pub fn startup_step(step: &str) {
    let Some(s) = STATE.get() else { return };
    if s.journal.lock().is_ok_and(|j| j.running) {
        return;
    }
    phase(step);
}

/// Where a native crash handler writes what it caught for this run: a small JSON file
/// (`code`, `name`, `address`, `module`, `offset`, `detail`, `thread`, and from macOS
/// `thread_name` and `frames`) and a minidump. The next
/// start reports both with this run's unclean exit. `None` before [`install`] or without a journal.
pub fn native_paths() -> Option<(PathBuf, PathBuf)> {
    let s = STATE.get()?;
    let j = s.journal.lock().ok()?;
    j.path.as_ref().map(|p| native_paths_for(p))
}

fn native_paths_for(journal: &Path) -> (PathBuf, PathBuf) {
    (journal.with_extension("native.json"), journal.with_extension("dmp"))
}

/// Crash details whose journal is gone (their report was written, or never will be).
fn remove_stray_crash_files(dir: &Path) {
    for path in fs::read_dir(dir.join("sessions")).into_iter().flatten().flatten().map(|e| e.path()).take(200) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let stem = name
            .strip_suffix(".native.json")
            .or_else(|| name.strip_suffix(".dmp"))
            .or_else(|| name.strip_suffix(".exit.json"))
            .or_else(|| name.rsplit_once(".compute-").filter(|(_, seq)| seq.parse::<u64>().is_ok()).map(|(stem, _)| stem));
        if let Some(stem) = stem
            && !path.with_file_name(format!("{stem}.jsonl")).exists()
        {
            let _ = fs::remove_file(&path);
        }
    }
}

/// The app is closing normally: its journal goes, and repeat counts are written.
pub fn end_session() {
    let Some(s) = STATE.get() else { return };
    if let Ok(mut j) = s.journal.lock() {
        // The session ended cleanly: the journal says so before it goes. A journal that stays
        // (the removal failed, the machine stopped in between) is then not an unclean exit at
        // the next start: the `reported` flag says there is nothing left to report.
        j.record(&json!({ "reported": "clean" }));
        if let Some(path) = j.path.take() {
            j.file = None;
            // Best-effort: a journal that cannot go is not an unclean exit (it says so).
            let _ = fs::remove_file(path);
        }
    }
    let counts: Vec<(u64, String)> = s.known.lock().map(|k| k.values().filter(|(n, _)| *n > 0).cloned().collect()).unwrap_or_default();
    for (n, id) in counts {
        bump(&s.dir, &id, n);
    }
}

/// The window's graphics device was lost (#4172) and the app is closing to start again: a
/// `device_lost` report, written now (the next start can't learn the reason any other way), so
/// the next start offers it with this run's renderer and log as it does a crash. The same loss
/// again (its signature: the driver's reason, digits ignored) is counted, not written again.
/// Returns the report's id when one was written.
pub fn device_lost(reason: &str) -> Option<String> {
    device_lost_report(reason, false)
}

/// A lost graphics device that was replaced in the same session (our window runner's in-place
/// recovery): nothing closed, so it is no crash, but it is kept as a report of its own kind,
/// `device_lost_recovered`, with the run's renderer (API, adapter, driver: [`set_environment`]),
/// so how often drivers reset can be counted (`diagnostics.crash_reports`). Like recovered kernel
/// panics it is not announced and is dropped first when reports are pruned.
pub fn device_lost_recovered(reason: &str) -> Option<String> {
    device_lost_report(reason, true)
}

fn device_lost_report(reason: &str, recovered: bool) -> Option<String> {
    let state = STATE.get()?;
    let reason = limited(reason.trim(), MAX_MESSAGE);
    let said = if reason.is_empty() { "no reason given".to_string() } else { reason.clone() };
    let (message, location, kind) = if recovered {
        (
            format!("The graphics device was lost and SolidCraft made a new one; the session went on: {said}"),
            "graphics device lost, replaced",
            "device_lost_recovered",
        )
    } else {
        (format!("The graphics device was lost (the graphics driver stopped responding or was reset): {said}"), "graphics device lost", "device_lost")
    };
    let p = Panic {
        message,
        location: location.into(),
        thread: std::thread::current().name().unwrap_or("(unnamed)").to_string(),
        backtrace: Vec::new(),
        recovered,
        on_pool: false,
        signature: signature(location, &said),
    };
    let known = state.known.lock().ok().and_then(|k| k.get(&p.signature).map(|e| e.1.clone()));
    let (written, on_file) = match known {
        Some(id) => {
            bump(&state.dir, &id, 1);
            (None, Some(id))
        }
        None => {
            let id = write_from_journal(state, kind, Some(&p));
            (id.clone(), id)
        }
    };
    // Reported (or counted): the journal left behind, should the process end before its clean
    // exit, is not an unclean exit at the next start.
    // A replaced device leaves the session running: a later crash in it is still its own report.
    if let Some(id) = on_file.as_ref().filter(|_| !recovered)
        && let Ok(mut j) = state.journal.try_lock()
    {
        j.record(&json!({ "reported": id }));
    }
    if let Some(id) = &written {
        if recovered {
            solidcraft_geom::note!("SolidCraft graphics: device lost and replaced; recorded in {}", state.dir.join(id).display());
        } else {
            solidcraft_geom::note!("SolidCraft graphics: device lost; crash report {}", state.dir.join(id).display());
        }
    }
    written
}

/// The startup steps that are the graphics coming up (egui-wgpu's and the app's): a run that died
/// in one died in the graphics driver, as far as anyone can tell.
pub const GRAPHICS_STEPS: &[&str] = &[
    // The app's own step around eframe making the window, its surface, adapter and device.
    "window",
    "graphics instance",
    "window surface",
    "adapter request",
    "adapter chosen",
    "device creation",
    "egui renderer (shader compile)",
    "surface configure",
    "first frame (present)",
    "viewport pipelines (shader compile)",
    "first frame",
];

/// The start of a native crash's module name (lowercase, no folder) that is a graphics driver
/// or graphics API runtime: Intel, NVIDIA, AMD, Apple, Mesa, and the APIs' loaders.
const GRAPHICS_MODULES: &[&str] = &[
    "igvk",
    "igd",
    "ig9icd",
    "ig7icd",
    "ig75icd",
    "igxelp",
    "igc",
    "nvogl",
    "nvwgf",
    "nvd3dum",
    "nvldumd",
    "nvvk",
    "nvcuda",
    "atio",
    "atig",
    "atiumd",
    "aticfx",
    "amdvlk",
    "amdxc",
    "amdxx",
    "vulkan-1",
    "d3d12",
    "d3d11",
    "dxgi",
    "opengl32",
    "libgl",
    "libegl",
    "libvulkan",
    "libnvidia",
    "libagx",
    "agxmetal",
    "libmetal",
    "radeonsi",
    "iris_dri",
    "swrast_dri",
    "libvk_swiftshader",
];

/// Whether a report (`report.json`) is a graphics failure: a lost device, a run that died in a
/// graphics startup step ([`GRAPHICS_STEPS`]), or a native crash in a graphics driver
/// ([`GRAPHICS_MODULES`]).
pub fn graphics_failure(report: &Value) -> bool {
    let kind = report.get("kind").and_then(Value::as_str).unwrap_or_default();
    if kind == "device_lost" || kind == "device_lost_recovered" {
        return true;
    }
    if kind != "unclean_exit" {
        return false;
    }
    let step = report.get("startup_phase").and_then(|p| p.get("step")).and_then(Value::as_str);
    if step.is_some_and(|s| GRAPHICS_STEPS.contains(&s)) {
        return true;
    }
    let module = report.get("native").and_then(|n| n.get("module")).and_then(Value::as_str).unwrap_or_default();
    let short = module.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    !short.is_empty() && GRAPHICS_MODULES.iter().any(|m| short.starts_with(m))
}

/// The graphics a run recorded ([`set_environment`]): its API, adapter and driver.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graphics {
    /// The API as wgpu names it (`Vulkan`, `Dx12`, `Gl`, `Metal`).
    pub api: String,
    /// The adapter's name.
    pub adapter: String,
    /// `IntegratedGpu`, `DiscreteGpu`, `Cpu`, … when recorded.
    pub device_type: Option<String>,
    /// The driver's name and version, when recorded.
    pub driver: Option<String>,
}

impl Graphics {
    /// The API as the Graphics preference names it (`vulkan`, `dx12`, `gl`, `metal`).
    pub fn api_id(&self) -> Option<&'static str> {
        match self.api.as_str() {
            "Vulkan" => Some("vulkan"),
            "Dx12" => Some("dx12"),
            "Gl" => Some("gl"),
            "Metal" => Some("metal"),
            _ => None,
        }
    }
}

/// The graphics in a renderer line ([`set_environment`]): `Renderer: <API> <adapter>
/// (<device type>, driver <driver>)[, MSAA <n>x]`, and from earlier releases `Renderer: <API>
/// <adapter> (<driver>), MSAA <n>x`. None for a line that names no API.
pub fn graphics(environment: &str) -> Option<Graphics> {
    let line = environment.trim().strip_prefix("Renderer:")?.trim();
    let line = match line.rfind(", MSAA ") {
        Some(i) if line[i..].ends_with('x') => &line[..i],
        _ => line,
    };
    let (api, rest) = line.split_once(' ').unwrap_or((line, ""));
    if !matches!(api, "Vulkan" | "Dx12" | "Gl" | "Metal" | "BrowserWebGpu") {
        return None;
    }
    let rest = rest.trim();
    // The last bracketed group, brackets inside it (a driver's `Mesa 25.0 (LLVM 19.1.7)`) kept.
    let open = rest.strip_suffix(')').and_then(|body| {
        let mut depth = 0usize;
        for (i, c) in body.char_indices().rev() {
            match c {
                ')' => depth += 1,
                '(' if depth == 0 => return Some(i),
                '(' => depth -= 1,
                _ => {}
            }
        }
        None
    });
    let (adapter, inner) = match open {
        Some(i) => (&rest[..i], Some(&rest[i + 1..rest.len() - 1])),
        None => (rest, None),
    };
    let (device_type, driver) = match inner {
        Some(inner) => match inner.split_once(", driver ") {
            Some((t, d)) => (Some(t.trim().to_string()), Some(d.trim().to_string())),
            None => match inner.strip_prefix("driver ") {
                Some(d) => (None, Some(d.trim().to_string())),
                None if inner.ends_with("Gpu") || inner == "Cpu" || inner == "Other" => (Some(inner.to_string()), None),
                None => (None, Some(inner.trim().to_string())),
            },
        },
        None => (None, None),
    };
    Some(Graphics { api: api.to_string(), adapter: adapter.trim().to_string(), device_type, driver: driver.filter(|d| !d.is_empty()) })
}

/// Run `f`, which may panic with a message `is_expected` knows: a failure the caller catches and
/// tells the user about itself (a system dialog that cannot be made), so no crash report is
/// written for it. Any other panic is reported as usual.
pub fn expected<T>(is_expected: fn(&str) -> bool, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<fn(&str) -> bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            EXPECTED.with(|e| e.set(self.0));
        }
    }
    let _restore = Restore(EXPECTED.with(|e| e.replace(Some(is_expected))));
    f()
}

/// The panic hook. Returns true when the panic was recorded for a command or the kernel (which
/// will catch it), so the default "thread panicked" message is not printed.
fn hook(info: &std::panic::PanicHookInfo<'_>) -> bool {
    let Some(state) = STATE.get() else { return false };
    if IN_HOOK.swap(true, Ordering::SeqCst) {
        return false;
    }
    let message = limited(info.payload_as_str().unwrap_or("(not a text message)"), MAX_MESSAGE);
    let location = info.location().map_or_else(|| "(unknown)".to_string(), |l| format!("{}:{}", l.file(), l.line()));
    if EXPECTED.with(Cell::get).is_some_and(|known| known(&message)) {
        solidcraft_geom::note!("SolidCraft: {message} ({location})");
        IN_HOOK.store(false, Ordering::SeqCst);
        return true;
    }
    if graphics_device_lost(&message, &location, std::thread::current().name()) {
        // What met the loss survives it (the window's painter, a command), and the app starts
        // again as for any lost device: not a crash to report.
        solidcraft_geom::note!("SolidCraft graphics: the device was lost during GPU work ({location}); starting again");
        IN_HOOK.store(false, Ordering::SeqCst);
        return true;
    }
    let sig = signature(&location, &message);
    let recovered = solidcraft_kernel::guarded();
    let in_command = IN_COMMAND.with(Cell::get) > 0;
    // A pool worker does not inherit this thread's command scope or guard flag.
    let on_pool = !in_command && solidcraft_kernel::on_pool_thread();
    let command_open = on_pool && with_pool_panics(|g| g.commands > 0);
    let quiet = recovered || in_command || command_open;
    // Already reported (this run or before): count it, nothing else. A panic outside commands
    // can end the app before `end_session` writes the counts, so its count goes to the report
    // now, and the journal says it was reported (or the next start reports an unclean exit).
    let known = state.known.lock().map(|mut k| {
        k.get_mut(&sig).map(|e| {
            if quiet {
                e.0 += 1;
            }
            e.1.clone()
        })
    });
    let repeat = match known {
        Ok(Some(id)) => {
            if !quiet {
                bump(&state.dir, &id, 1);
                if let Ok(mut j) = state.journal.try_lock() {
                    j.record(&json!({ "reported": id }));
                }
            }
            true
        }
        Ok(None) => false,
        Err(_) => true,
    };
    if repeat {
        IN_HOOK.store(false, Ordering::SeqCst);
        return quiet;
    }
    let thread = std::thread::current().name().unwrap_or("(unnamed)").to_string();
    let backtrace = backtrace_frames();
    let p = Panic { message, location, thread, backtrace, recovered, on_pool, signature: sig };
    let suppress = if in_command {
        // Reported with the design and the command when the outermost command ends.
        PENDING.with(|q| {
            let mut q = q.borrow_mut();
            if q.len() < 8 {
                q.push(p);
            }
        });
        solidcraft_geom::note!("SolidCraft: internal error caught in a command; a crash report will be written");
        true
    } else if on_pool {
        match hold_pool_panic(p) {
            PoolHold::Kept => {
                solidcraft_geom::note!("SolidCraft: internal error caught in a command; a crash report will be written");
                true
            }
            PoolHold::Now(p) => {
                let suppress = p.recovered;
                write_panic_now(state, &p);
                suppress
            }
        }
    } else {
        let suppress = p.recovered;
        write_panic_now(state, &p);
        suppress
    };
    IN_HOOK.store(false, Ordering::SeqCst);
    suppress
}

/// Queue a pool-worker panic when a command is still open. The check and the push share the
/// lock with [`Scope`], so the panic cannot land in the queue after [`command_done`] drained it.
fn hold_pool_panic(p: Panic) -> PoolHold {
    with_pool_panics(|g| {
        if g.commands == 0 {
            return PoolHold::Now(p);
        }
        if g.pending.len() < 8 {
            g.pending.push(p);
        }
        PoolHold::Kept
    })
}

/// What [`hold_pool_panic`] did with a pool-worker panic.
enum PoolHold {
    /// Queued; [`command_done`] reports it with the command.
    Kept,
    /// No command was open: the caller writes it at once.
    Now(Panic),
}

/// A panic outside any command: what the journal knows has to do.
fn write_panic_now(state: &State, p: &Panic) {
    let kind = if p.recovered { "kernel_panic_recovered" } else { "panic" };
    if let Some(id) = write_from_journal(state, kind, Some(p)) {
        solidcraft_geom::note!("SolidCraft: internal error; crash report {}", state.dir.join(&id).display());
        if !p.recovered
            && let Ok(mut j) = state.journal.try_lock()
        {
            j.record(&json!({ "reported": id }));
        }
    }
}

/// A panic inside wgpu that unwraps the driver's `Lost`: a graphics device reset (Windows' TDR)
/// met first by a queue write or a present, which wgpu-core unwraps instead of losing the device
/// (`PendingWrites::activate`, #10240). It is the device loss, not a SolidCraft bug.
fn graphics_device_lost(message: &str, location: &str, thread: Option<&str>) -> bool {
    let unwrapped = location.contains("wgpu-core") && message.ends_with(": Lost");
    // wgpu's own panic for a poll error it can't return, whose cause is the lost device, on the
    // thread that releases a lost device (#27752): that thread survives it and goes on releasing
    // (`window-gpu`'s `survive_lost_poll`). The same panic anywhere else ends the app and is a
    // crash to report.
    // The startup anti-aliasing check survives the same panic on the thread that builds the
    // viewport pipelines (#35617).
    let released = matches!(thread, Some(LOST_DEVICE_THREAD | PIPELINES_THREAD))
        && location.contains("wgpu_core.rs")
        && message.starts_with("Error in Device::poll:")
        && message.lines().map(str::trim).rfind(|l| !l.is_empty()) == Some("Parent device is lost");
    // wgpu-hal's Vulkan swap chain destroyed with a frame still taken, on the same thread as it
    // drops the lost device's surfaces (#28986): that thread survives it too
    // (`window-gpu`'s `survive_lost_release`).
    let dropped = thread == Some(LOST_DEVICE_THREAD)
        && location.contains("wgpu-hal")
        && location.contains("swapchain")
        && message.starts_with("Trying to destroy a SwapchainAcquireSemaphore that is still in use");
    // egui-wgpu gets no staging buffer for a frame of the UI: the device is lost, or is given up
    // for a new one. The window's painter catches it on the thread that draws the windows and
    // skips the frame (`window-gpu`'s `upload_buffers`, #42766).
    let skipped = thread == Some(WINDOW_THREAD)
        && location.contains("egui-wgpu")
        && location.contains("renderer.rs")
        && message.starts_with("Failed to create staging buffer for ");
    unwrapped || released || dropped || skipped
}

/// The name Rust gives the thread the program starts on, which draws the windows.
const WINDOW_THREAD: &str = "main";

/// The name of `window-gpu`'s thread that releases a lost device (`Painter::reset_device`).
const LOST_DEVICE_THREAD: &str = "lost device";

/// The name of `viewport-gpu`'s thread that builds the pipelines and runs the startup check.
const PIPELINES_THREAD: &str = "viewport pipelines";

/// Marks a command running on this thread; panics inside it wait for [`command_done`].
pub(crate) struct Scope(bool);

impl Scope {
    /// Open a command scope on this thread, and count it in [`POOL_PANICS`] so pool-worker panics
    /// are held until it ends. Does nothing when crash reporting is off.
    pub(crate) fn enter() -> Scope {
        if !enabled() {
            return Scope(false);
        }
        IN_COMMAND.with(|c| c.set(c.get() + 1));
        with_pool_panics(|g| g.commands = g.commands.saturating_add(1));
        Scope(true)
    }
}

impl Drop for Scope {
    /// Close the scope [`Scope::enter`] opened, on this thread and in [`POOL_PANICS`].
    fn drop(&mut self) {
        if self.0 {
            IN_COMMAND.with(|c| c.set(c.get().saturating_sub(1)));
            with_pool_panics(|g| g.commands = g.commands.saturating_sub(1));
        }
    }
}

/// A top-level command is about to run: the journal records it (only for the app's own design,
/// `Session::crash_journal`).
pub(crate) fn command_begin(s: &Session, id: &str, params: &Value) {
    let Some(state) = STATE.get() else { return };
    if !s.crash_journal {
        return;
    }
    let Ok(mut j) = state.journal.lock() else { return };
    let ptr = std::sync::Arc::as_ptr(&s.doc) as usize;
    if ptr != j.last_doc {
        // The design changed outside commands (opened, a new tab, a dialog): what is it now?
        j.rebase(&journal_base(s), &s.doc, Some(s.ids.seed()));
    }
    j.run(id, params);
}

fn journal_base(s: &Session) -> Value {
    if s.is_dirty() {
        json!("unknown")
    } else if let Some(path) = &s.path {
        json!({ "file": path })
    } else if s.doc.features.is_empty() {
        json!("new")
    } else {
        json!("unknown")
    }
}

/// Record a successful isolated command only after its entire transaction is accepted.
pub(crate) fn accepted_command(
    s: &Session,
    before: &std::sync::Arc<Document>,
    after: &std::sync::Arc<Document>,
    id: &str,
    params: &Value,
    changed: bool,
) {
    let Some(state) = STATE.get() else { return };
    if !s.crash_journal {
        return;
    }
    let Ok(mut j) = state.journal.lock() else { return };
    let ptr = std::sync::Arc::as_ptr(before) as usize;
    if ptr != j.last_doc {
        let at_session = std::sync::Arc::ptr_eq(&s.doc, before);
        let base = if at_session { journal_base(s) } else { json!("unknown") };
        j.rebase(&base, before, at_session.then(|| s.ids.seed()));
    }
    j.run(id, params);
    j.done(&Ok(()), changed);
    j.follow(after);
}

/// A top-level command ended: the journal records how, and panics caught inside it are reported
/// with `before` (the design it started from) and the command (its id, its parameters and the
/// session's id seed when it started), which together reproduce them.
pub(crate) fn command_done(
    journaled: bool,
    changed: bool,
    before: &Document,
    after: &std::sync::Arc<Document>,
    (id, params, ids): (&str, &Value, u64),
    outcome: std::result::Result<(), String>,
) {
    let Some(state) = STATE.get() else { return };
    if journaled && let Ok(mut j) = state.journal.lock() {
        j.done(&outcome, changed);
        j.follow(after);
    }
    if IN_COMMAND.with(Cell::get) > 0 {
        return;
    }
    let mut pending: Vec<Panic> = PENDING.with(|q| std::mem::take(&mut *q.borrow_mut()));
    // Scope has already ended. Pool panics stay queued while another command is still open;
    // otherwise they belong to the command that just finished.
    pending.extend(with_pool_panics(|g| if g.commands == 0 { std::mem::take(&mut g.pending) } else { Vec::new() }));
    // A worker is not inside `guard`. When the kernel caught an internal error for this command
    // ([`kernel_caught`]), that catch was the worker's panic, resumed on the calling thread.
    let kernel_error = KERNEL_CAUGHT.with(|c| c.replace(false));
    for mut p in pending {
        if p.on_pool && kernel_error {
            p.recovered = true;
        }
        let kind = if p.recovered { "kernel_panic_recovered" } else { "command_panic" };
        let (openable, left_out) = drawing::openable(before);
        // A container, as the design's own file is: it carries binary data a JSON design can't.
        // Kept even when it would not open again: that may be the fault.
        let design = solidcraft_io::write_design_container_as_is(&openable).ok();
        let replay = json!({ "commands": [crate::old_certificates::command(id, params)], "ids": ids });
        let recent = if journaled { read_live_journal(state).recent } else { Vec::new() };
        let extra = Extra {
            command: Some(crate::old_certificates::command(id, params)),
            design,
            replay: Some(replay),
            recent,
            base: json!("the design as it was when the command started"),
            notes: left_out,
            // This run, as its journal names it: the log the app keeps finds its lines by it.
            fields: [("run".to_string(), json!({ "pid": std::process::id(), "start": utc(state.started) }))].into_iter().collect(),
            attach: Vec::new(),
        };
        before.runs_on.run(|| write_report(state, kind, Some(&p), extra));
    }
}

/// An autosave just wrote the design to `file` (or found nothing unsaved: `file` is then the
/// design's own file, or `None` for a new design or one that cannot be named): replays start
/// from there.
pub(crate) fn rebased(s: &Session, file: Option<&Path>, autosave: bool) {
    let Some(state) = STATE.get() else { return };
    if !s.crash_journal {
        return;
    }
    let Ok(mut j) = state.journal.lock() else { return };
    let base = match (file, autosave) {
        (Some(f), true) => json!({ "autosave": f.to_string_lossy() }),
        (Some(f), false) => json!({ "file": f.to_string_lossy() }),
        (None, _) if s.doc.features.is_empty() => json!("new"),
        _ => json!("unknown"),
    };
    j.rebase(&base, &s.doc, Some(s.ids.seed()));
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
enum ComputeBase {
    Fresh { ids: u64 },
    Journal { generation: u64, bytes: u64 },
}

/// A separate replay for commands that run on a copy. Nothing reaches the live journal until
/// the application accepts the result through `accepted_command`.
#[derive(Default)]
pub(crate) struct Compute {
    fresh: bool,
    trace: Option<Box<ComputeTrace>>,
}

impl Compute {
    pub(crate) fn fresh() -> Self {
        Self { fresh: true, trace: None }
    }
}

struct ComputeTrace {
    base: Option<ComputeBase>,
    /// The kernel of its own the design ran on at the `base`.
    base_kernel: Option<Value>,
    doc: std::sync::Weak<Document>,
    commands: Vec<Value>,
    bytes: u64,
}

impl ComputeTrace {
    fn forget_replay(&mut self) {
        self.base = None;
        self.commands.clear();
    }
}

pub(crate) struct ComputeCommand {
    path: PathBuf,
    command: Value,
    bytes: u64,
}

impl Drop for ComputeCommand {
    fn drop(&mut self) {
        COMPUTING_COPY.set(false);
        if fs::remove_file(&self.path).is_err() {
            let _ = OpenOptions::new().write(true).truncate(true).open(&self.path);
        }
    }
}

pub(crate) fn compute_begin(s: &mut Session, id: &str, params: &Value) -> Option<ComputeCommand> {
    if s.crash_journal {
        return None;
    }
    let detached = s.crash_compute.as_ref()?.fresh;
    if COMPUTING_COPY.get() {
        return None;
    }
    let id = crate::find_command(id)?.id;
    let state = STATE.get()?;
    let (path, base) = {
        let j = state.journal.lock().ok()?;
        let fresh = j.last_doc == 0 && !s.is_dirty() && s.path.is_none() && s.doc.features.is_empty();
        let base = if detached || fresh {
            Some(ComputeBase::Fresh { ids: s.ids.seed() })
        } else if !j.full && j.last_doc == std::sync::Arc::as_ptr(&s.doc) as usize {
            Some(ComputeBase::Journal { generation: j.generation, bytes: j.running_at.unwrap_or(j.bytes) })
        } else {
            None
        };
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        (j.path.as_ref()?.with_extension(format!("compute-{seq}")), base)
    };
    let doc = std::sync::Arc::downgrade(&s.doc);
    let kernel = own_kernel(&s.doc);
    let compute = s.crash_compute.as_mut()?;
    let new = || Box::new(ComputeTrace { base, base_kernel: kernel.clone(), doc: doc.clone(), commands: Vec::new(), bytes: 0 });
    let trace = compute.trace.get_or_insert_with(new);
    if !trace.doc.ptr_eq(&doc) {
        trace.forget_replay();
    }
    // History copied from the window is not part of a saved design or autosave.
    if matches!(id, "edit.undo" | "edit.redo") {
        trace.forget_replay();
    }
    let command = if kept_params(params).is_some() {
        json!({"command": id, "params": params})
    } else {
        trace.forget_replay();
        json!({"command": id, "params_omitted": true})
    };
    let bytes = command.to_string().len() as u64 + 1;
    if trace.bytes + bytes > MAX_JOURNAL_BYTES {
        trace.forget_replay();
    }
    let thread = std::thread::current().name().map(|name| limited(name, 63));
    let record = json!({
        "base": trace.base,
        "base_kernel": trace.base_kernel,
        "commands": trace.commands,
        "running": command,
        "thread": thread,
        "kernel": kernel,
    })
    .to_string();
    // One small file per active command keeps concurrent copies separate. A file cut short
    // during the write does not name a command that had yet to start.
    let Ok(mut file) = OpenOptions::new().write(true).create_new(true).open(&path) else {
        trace.forget_replay();
        return None;
    };
    let run = ComputeCommand { path, command, bytes };
    COMPUTING_COPY.set(true);
    if file.write_all(record.as_bytes()).is_err() {
        trace.forget_replay();
    }
    Some(run)
}

pub(crate) fn compute_done(s: &mut Session, mut run: ComputeCommand, succeeded: bool) {
    if let Some(trace) = s.crash_compute.as_mut().and_then(|compute| compute.trace.as_mut()) {
        let doc = std::sync::Arc::downgrade(&s.doc);
        if !succeeded && !trace.doc.ptr_eq(&doc) {
            trace.forget_replay();
        }
        trace.doc = doc;
        // A successful command can affect the next one without changing the document, for
        // example by filling the clipboard. Keep it in the copy's bounded local replay.
        if succeeded && trace.base.is_some() {
            trace.commands.push(std::mem::take(&mut run.command));
            trace.bytes += run.bytes;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The journal

/// The kernel `doc` runs on when it has one of its own, as a report records it; `None` for a
/// design on the program's, which the journal's first line names.
fn own_kernel(doc: &Document) -> Option<Value> {
    doc.runs_on.name()?;
    serde_json::to_value(doc.runs_on.run(solidcraft_kernel::kernel_route)).ok()
}

/// The kernel a report's `kernel` says all the work ran on; `None` for one that asks another first.
fn only_kernel(kernel: &Value) -> Option<&str> {
    kernel.get("route")?.as_str()?.strip_prefix("all ")
}

/// Puts the design a report is replayed on, `s`, on the kernel it ran on at the start of the replay, for
/// a design that ran on one of its own: built again there, unless opening it here did so. A command that
/// put the design on another kernel, the one it crashed on, does so again where designs run on that one.
///
/// # Errors
/// This build doesn't have one of the two: the replay would say nothing about the crash.
pub fn replay_on_its_kernel(s: &mut Session, report: &Value) -> std::result::Result<(), String> {
    use solidcraft_kernel::held_kernel::{WorkKernel, for_designs};
    let program = serde_json::to_value(solidcraft_kernel::kernel_route()).ok();
    let here = own_kernel(&s.doc).or_else(|| program.clone());
    let then = report.get("base_kernel").or_else(|| report.get("kernel"));
    let crashed_on = report.get("kernel").and_then(only_kernel);
    let by_a_command = crashed_on.filter(|name| ![then, program.as_ref()].iter().any(|k| k.and_then(only_kernel) == Some(name)));
    if let Some(name) = by_a_command.filter(|name| for_designs().is_none_or(|kernel| kernel.name() != *name)) {
        return Err(format!("the design crashed on the kernel {name}, and this build runs no designs on it"));
    }
    let Some(name) = then.and_then(only_kernel).filter(|name| here.as_ref().and_then(only_kernel) != Some(name)) else {
        return Ok(());
    };
    let kernel = match for_designs().filter(|kernel| kernel.name() == name) {
        Some(kernel) => kernel,
        None => WorkKernel::named(name).map_err(|e| format!("the design ran on a kernel this build can't replay it on: {e}"))?,
    };
    s.opened_on(solidcraft_doc::kernel_stamp::RunsOn::only(kernel));
    s.rebuild_on_kernel();
    Ok(())
}

struct Journal {
    path: Option<PathBuf>,
    file: Option<File>,
    bytes: u64,
    full: bool,
    generation: u64,
    last_doc: usize,
    /// The kernel of its own the design runs on, as the journal's last line about it says.
    kernel: Option<&'static str>,
    header: String,
    /// Where the running command's line starts (to take it back when it changed nothing).
    running_at: Option<u64>,
    /// The latest startup step's line and name, and the renderer's line (kept across rebases).
    phase: Option<String>,
    phase_step: Option<String>,
    /// The app reached [`RUNNING`] once: later startup steps are not startup ([`startup_step`]).
    running: bool,
    environment: Option<String>,
}

impl Journal {
    fn open(dir: &Path, build: &Build, started: u64) -> Journal {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = dir.join("sessions").join(format!("{}-{}-{seq}.jsonl", stamp(started), std::process::id()));
        // Append-only handles cannot truncate on Windows; seek explicitly for each write.
        let file = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path).ok().filter(|f| f.try_lock().is_ok());
        let header = json!({
            "start": utc(started),
            "pid": std::process::id(),
            "version": build.version,
            "commit": build.commit,
            "arch": std::env::consts::ARCH,
            "kernel": solidcraft_kernel::kernel_route(),
        })
        .to_string();
        let mut j = Journal {
            path: file.as_ref().map(|_| path),
            file,
            bytes: 0,
            full: false,
            generation: 0,
            last_doc: 0,
            kernel: None,
            header,
            running_at: None,
            phase: None,
            phase_step: None,
            running: false,
            environment: None,
        };
        j.start_at(&json!("new"), 0, None, None);
        j
    }

    fn write(&mut self, line: &str) {
        let Some(f) = &mut self.file else { return };
        if f.seek(SeekFrom::End(0)).and_then(|_| f.write_all(line.as_bytes())).and_then(|()| f.write_all(b"\n")).is_err() {
            self.file = None;
        }
        self.bytes += line.len() as u64 + 1;
    }

    fn record(&mut self, v: &Value) {
        self.write(&v.to_string());
    }

    /// A new base: `base`, the design `doc` the commands after it start from, and `ids`, the
    /// session's id seed there. It names the kernel of a design that has one of its own.
    fn rebase(&mut self, base: &Value, doc: &std::sync::Arc<Document>, ids: Option<u64>) {
        self.start_at(base, std::sync::Arc::as_ptr(doc) as usize, ids, own_kernel(doc));
        self.kernel = doc.runs_on.name();
    }

    /// The design is `doc` after a command: says so where that put it on another kernel, as opening a
    /// design does. A full journal takes this line too: a crash is told apart by its kernel.
    fn follow(&mut self, doc: &std::sync::Arc<Document>) {
        self.last_doc = std::sync::Arc::as_ptr(doc) as usize;
        let name = doc.runs_on.name();
        if name != self.kernel {
            self.record(&json!({ "kernel": own_kernel(doc) }));
        }
        self.kernel = name;
    }

    fn start_at(&mut self, base: &Value, doc: usize, ids: Option<u64>, kernel: Option<Value>) {
        if let Some(f) = &self.file
            && f.set_len(0).is_err()
        {
            self.file = None;
        }
        self.bytes = 0;
        self.full = false;
        self.generation = SEQ.fetch_add(1, Ordering::Relaxed);
        self.running_at = None;
        self.last_doc = doc;
        let h = self.header.clone();
        self.write(&h);
        let mut line = json!({ "base": base, "generation": self.generation });
        if let Some(ids) = ids {
            line["ids"] = json!(ids);
        }
        if let Some(kernel) = kernel {
            line["kernel"] = kernel;
        }
        self.record(&line);
        for line in [self.phase.clone(), self.environment.clone()].into_iter().flatten() {
            self.write(&line);
        }
    }

    fn run(&mut self, id: &str, params: &Value) {
        if self.full {
            return;
        }
        if self.bytes > MAX_JOURNAL_BYTES {
            self.full = true;
            self.record(&json!({ "full": true }));
            return;
        }
        self.running_at = Some(self.bytes);
        let id = Value::String(id.to_string()).to_string();
        let line = match kept_params(params) {
            Some(p) => format!("{{\"run\":{id},\"params\":{p}}}"),
            None => format!("{{\"run\":{id},\"params_omitted\":true}}"),
        };
        self.write(&line);
    }

    fn done(&mut self, outcome: &std::result::Result<(), String>, changed: bool) {
        let at = self.running_at.take();
        if self.full {
            return;
        }
        match outcome {
            // Nothing changed: take the command's line back (one truncate, no write).
            Ok(()) if !changed => {
                if let (Some(at), Some(f)) = (at, &self.file) {
                    if f.set_len(at).is_ok() {
                        self.bytes = at;
                    } else {
                        self.file = None;
                    }
                }
            }
            Ok(()) => self.write("{\"ok\":true}"),
            Err(e) => self.record(&json!({ "ok": false, "error": limited(e, 300) })),
        }
    }
}

/// What a journal says.
#[derive(Default)]
struct JournalRead {
    header: Value,
    base: Value,
    generation: Option<u64>,
    /// The session's id seed at the base, when it was kept.
    ids: Option<u64>,
    /// The kernel of the design, when it had one of its own.
    kernel: Option<Value>,
    /// The same at the base, where the replay starts.
    base_kernel: Option<Value>,
    /// Commands since the base that changed something or did nothing wrong, in order.
    replay: Vec<Value>,
    /// The command that was running, if one was.
    in_flight: Option<Value>,
    computing: bool,
    recent: Vec<Value>,
    complete: bool,
    full: bool,
    reported: bool,
    /// The latest startup step and how many milliseconds after the start it began.
    phase: Option<(String, u64)>,
    /// The renderer, once known.
    environment: Option<String>,
    /// The frame the window was stuck in when the journal ended ([`window_stuck`]): what it was
    /// doing and how many milliseconds it had run then.
    stuck: Option<(String, u64)>,
    /// A line did not read (cut off as the app died while writing it, or damaged), or the file
    /// did not: what follows the last good line is not known.
    torn: bool,
}

#[derive(serde::Deserialize)]
struct UnfinishedCompute {
    base: Option<ComputeBase>,
    commands: Vec<Value>,
    running: Value,
    thread: Option<String>,
    kernel: Option<Value>,
    base_kernel: Option<Value>,
}

impl JournalRead {
    fn use_compute(&mut self, journal: &Path, native_thread: Option<&str>) {
        let Some((dir, stem)) = journal.parent().zip(journal.file_stem().and_then(|s| s.to_str())) else { return };
        let prefix = format!("{stem}.compute-");
        let latest = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let seq: u64 = entry.file_name().to_str()?.strip_prefix(&prefix)?.parse().ok()?;
                if !entry.file_type().ok()?.is_file() {
                    return None;
                }
                let mut bytes = Vec::new();
                File::open(entry.path()).ok()?.take(MAX_JOURNAL_BYTES + (8 << 10)).read_to_end(&mut bytes).ok()?;
                let work: UnfinishedCompute = serde_json::from_slice(&bytes).ok()?;
                if native_thread.is_some_and(|thread| work.thread.as_deref() != Some(thread)) {
                    return None;
                }
                crate::find_command(work.running.get("command")?.as_str()?)?;
                Some((seq, work))
            })
            .max_by_key(|(seq, _)| *seq);
        let Some((_, work)) = latest else { return };
        self.in_flight = Some(work.running);
        self.computing = true;
        self.kernel = work.kernel;
        self.base_kernel.clone_from(&self.kernel);
        self.replay.clear();
        self.ids = None;
        self.base = json!("unknown");
        self.complete = false;
        match work.base {
            Some(ComputeBase::Fresh { ids }) => {
                self.base = json!("new");
                self.base_kernel = work.base_kernel;
                self.ids = Some(ids);
            }
            Some(ComputeBase::Journal { generation, bytes }) if self.generation == Some(generation) && bytes <= MAX_JOURNAL_BYTES => {
                let Ok(file) = File::open(journal) else { return };
                let prefix = read_journal_prefix(file, bytes);
                if prefix.torn || !prefix.complete || prefix.generation != Some(generation) || prefix.in_flight.is_some() {
                    return;
                }
                self.base = prefix.base;
                self.ids = prefix.ids;
                self.base_kernel = prefix.base_kernel;
                self.replay = prefix.replay;
            }
            _ => return,
        }
        self.replay.extend(work.commands);
        self.complete = true;
    }
}

// Read through the lock-owning file object. On Windows an independently opened
// handle cannot read a live journal's exclusively locked byte range.
fn read_live_journal(state: &State) -> JournalRead {
    state.journal.try_lock().ok().and_then(|j| j.file.as_ref()?.try_clone().ok().map(read_journal_file)).unwrap_or_default()
}

fn read_journal(path: &Path) -> JournalRead {
    File::open(path).ok().map(read_journal_file).unwrap_or_default()
}

fn read_journal_file(file: File) -> JournalRead {
    read_journal_prefix(file, MAX_JOURNAL_BYTES + (64 << 10))
}

fn read_journal_prefix(mut file: File, bytes: u64) -> JournalRead {
    let mut text = String::new();
    let read = file.seek(SeekFrom::Start(0)).is_ok() && file.take(bytes).read_to_string(&mut text).is_ok();
    let mut r = JournalRead { complete: true, torn: !read || !(text.is_empty() || text.ends_with('\n')), ..Default::default() };
    let mut running: Option<Value> = None;
    for (i, line) in text.lines().enumerate() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            r.torn |= !line.trim().is_empty();
            continue;
        };
        if i == 0 {
            r.header = v;
            continue;
        }
        // Startup steps, the renderer and a stuck frame say nothing about whether the run was
        // reported.
        if v.get("phase").is_none() && v.get("environment").is_none() && v.get("stuck").is_none() {
            r.reported = v.get("reported").is_some();
        }
        if let Some(b) = v.get("base") {
            r.base = b.clone();
            r.generation = v.get("generation").and_then(Value::as_u64);
            r.ids = v.get("ids").and_then(Value::as_u64);
            r.kernel = v.get("kernel").cloned();
            r.base_kernel.clone_from(&r.kernel);
            r.replay.clear();
            r.recent.clear();
            running = None;
        } else if let Some(kernel) = v.get("kernel") {
            r.kernel = Some(kernel.clone()).filter(|kernel| !kernel.is_null());
        } else if let Some(id) = v.get("run") {
            let c = match v.get("params") {
                Some(p) => json!({ "command": id, "params": p }),
                None => {
                    r.complete = false;
                    json!({ "command": id, "params_omitted": true })
                }
            };
            running = Some(c);
        } else if let Some(ok) = v.get("ok").and_then(Value::as_bool) {
            if let Some(c) = running.take() {
                let mut shown = c.clone();
                shown["ok"] = json!(ok);
                if let Some(e) = v.get("error") {
                    shown["error"] = e.clone();
                }
                r.recent.push(shown);
                if ok {
                    r.replay.push(c);
                }
            }
        } else if v.get("full").is_some() {
            r.complete = false;
            r.full = true;
        } else if let Some(p) = v.get("phase").and_then(Value::as_str) {
            r.phase = Some((p.to_string(), v.get("ms").and_then(Value::as_u64).unwrap_or(0)));
        } else if let Some(e) = v.get("environment").and_then(Value::as_str) {
            r.environment = Some(e.to_string());
        } else if let Some(stuck) = v.get("stuck") {
            r.stuck = stuck.as_str().map(|what| (what.to_string(), v.get("ms").and_then(Value::as_u64).unwrap_or(0)));
        }
    }
    r.in_flight = running;
    let n = r.recent.len();
    r.recent.drain(..n.saturating_sub(RECENT));
    r
}

/// The largest native crash record [`dead_session`] reads.
const MAX_NATIVE_BYTES: u64 = 256 << 10;

/// What a run that died left in its journal, read before [`install`] turns it into a report: what
/// a restart after the crash tells the user (`apps/solidcraft/src/watchdog.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadSession {
    /// Changes made after the last recovery copy (autosave) or save: what the copy lacks. Counted
    /// only while the journal recorded every command ([`DeadSession::complete`]).
    pub changes_since_copy: usize,
    /// The journal recorded every command since its base (it did not fill up or skip any).
    pub complete: bool,
    /// The command that was running when the run died, if one was.
    pub in_flight: Option<String>,
    /// The run died in its graphics: a startup step that is graphics ([`GRAPHICS_STEPS`]) or a
    /// native crash in a graphics driver ([`GRAPHICS_MODULES`]).
    pub graphics: bool,
    /// A native crash handler recorded the crash (Windows, macOS).
    pub native: bool,
}

/// The journal `run` left in the crash folder `dir`, once it has ended (nobody holds its lock):
/// its process id, last written while the run lasted. `None` when there is none, or when it says
/// the run ended cleanly or was reported already.
pub fn dead_session(dir: &Path, run: &crate::recovery::Run) -> Option<DeadSession> {
    let path = journal_for_run(dir, run)?;
    let j = read_journal(&path);
    if j.reported {
        return None;
    }
    // A native record is small; a bigger one is not read.
    let native = File::open(native_paths_for(&path).0)
        .ok()
        .and_then(|f| {
            let mut bytes = Vec::new();
            f.take(MAX_NATIVE_BYTES + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= MAX_NATIVE_BYTES).then_some(bytes)
        })
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(Value::is_object);
    let step = j.phase.as_ref().map(|(p, _)| p.as_str()).filter(|p| *p != RUNNING);
    let module = native.as_ref().and_then(|n| n.get("module")).and_then(Value::as_str).unwrap_or_default();
    let short = module.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    let graphics = step.is_some_and(|s| GRAPHICS_STEPS.contains(&s)) || (!short.is_empty() && GRAPHICS_MODULES.iter().any(|m| short.starts_with(m)));
    Some(DeadSession {
        changes_since_copy: j.replay.len(),
        complete: j.complete && !j.torn,
        in_flight: j.in_flight.as_ref().and_then(|c| c.get("command")).and_then(Value::as_str).map(|c| limited(c, 200)),
        graphics,
        native: native.is_some(),
    })
}

/// Find the unlocked journal for this process and time range. A later process can reuse the pid.
fn journal_for_run(dir: &Path, run: &crate::recovery::Run) -> Option<PathBuf> {
    let written = |p: &Path| {
        fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs())
    };
    // This run's journal by its name and time first, then whether anybody holds it.
    fs::read_dir(dir.join("sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jsonl") && journal_pid(p) == Some(run.pid))
        .take(100)
        .find(|p| written(p).is_some_and(|t| run.covers(t)) && File::open(p).is_ok_and(|f| f.try_lock().is_ok()))
}

/// How the operating system reports a process ending. A Unix signal is distinct from a
/// process exiting with the shell's corresponding 128 + signal code.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessExit {
    Code(i32),
    Signal(i32),
}

impl std::fmt::Display for ProcessExit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            // Windows exception codes have their high bit set.
            Self::Code(n) if n < 0 => write!(f, "exit code 0x{:08X}", n.cast_unsigned()),
            Self::Code(n) => write!(f, "exit code {n}"),
            Self::Signal(n) => write!(f, "signal {n}"),
        }
    }
}

/// Keep the watchdog's observation beside the child's journal, even when it won't restart the app.
/// Clean sessions remove their journal. Without one there is no unclean exit to report.
pub fn record_exit(dir: &Path, run: &crate::recovery::Run, status: std::process::ExitStatus) {
    let exit = status.code().map(ProcessExit::Code);
    #[cfg(unix)]
    let exit = {
        use std::os::unix::process::ExitStatusExt;
        exit.or_else(|| status.signal().map(ProcessExit::Signal))
    };
    if let Some(exit) = exit
        && let Some(path) = journal_for_run(dir, run)
        && let Ok(bytes) = serde_json::to_vec(&exit)
    {
        let _ = solidcraft_io::write_atomic(&path.with_extension("exit.json"), &bytes, false);
    }
}

/// The process id in a journal's name (`<time>-<pid>-<seq>.jsonl`).
fn journal_pid(path: &Path) -> Option<u32> {
    let stem = path.file_stem()?.to_str()?;
    let mut parts = stem.rsplitn(3, '-');
    let _seq = parts.next()?;
    parts.next()?.parse().ok()
}

/// Journals of apps that are not running any more (nobody holds their lock).
fn dead_journals(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir.join("sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jsonl"))
        .take(100)
        .filter(|p| File::open(p).is_ok_and(|f| f.try_lock().is_ok()))
        .collect()
}

/// Names the app's own frames of a native crash's `walk` from the package's symbol index (the browser
/// has neither).
fn name_recorded(walk: &mut [String]) {
    #[cfg(not(target_arch = "wasm32"))]
    crate::crash_symbols::name_recorded(walk);
    #[cfg(target_arch = "wasm32")]
    let _ = walk;
}

/// The run with this journal `header` was this very build on this architecture, so its addresses are
/// this one's too.
fn same_build(header: &Value, build: &Build) -> bool {
    let is = |key: &str, value: &str| header.get(key).and_then(Value::as_str) == Some(value);
    is("version", build.version) && is("commit", build.commit) && is("arch", std::env::consts::ARCH)
}

/// Report the app that held `journal` and died without a clean exit (an abort, a native crash,
/// the process being killed), with what the journal knows. Nothing when the journal says the
/// crash was reported; a crash already on file only has its count raised. The native crash
/// record and minidump next to the journal are attached when the crash handler left them.
fn unclean_exit(dir: &Path, build: &Build, journal: &Path) {
    let mut j = read_journal(journal);
    let (native_file, dump_file) = native_paths_for(journal);
    let native = fs::read(&native_file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object);
    if j.reported {
        return;
    }
    // A full journal could have missed a foreground command. With a native thread name,
    // restrict copy candidates to that thread. Otherwise we only know what work was active.
    if j.in_flight.is_none() && !j.full {
        let native_thread = native.as_ref().and_then(|n| n.get("thread_name")).and_then(Value::as_str).filter(|s| !s.is_empty());
        j.use_compute(journal, native_thread);
    }
    let was = j.header.get("version").and_then(Value::as_str).unwrap_or("?");
    let when = j.header.get("start").and_then(Value::as_str).unwrap_or("?");
    let doing = j.in_flight.as_ref().and_then(|c| c.get("command")).and_then(Value::as_str);
    let signature_command = doing.map(|c| if j.computing { format!("copy {c}") } else { c.to_string() });
    // A run that never got to drawing died while starting up: say at which step.
    let starting = j.phase.as_ref().filter(|(p, _)| p != RUNNING).map(|(p, ms)| (p.clone(), *ms));
    let startup_signature = starting.as_ref().filter(|_| !j.computing);
    let during = match (&starting, doing) {
        (_, Some(c)) if j.computing => format!("while computing `{c}` beside the window"),
        (Some((p, ms)), _) => format!("during startup ({p}, {:.1} s after launch)", *ms as f64 / 1000.0),
        (None, Some(c)) => format!("while running `{c}`"),
        (None, None) => "between commands".to_string(),
    };
    // The window had stopped responding: closed then, most likely (#29140).
    let during = match &j.stuck {
        Some((what, ms)) => format!("{during}, the window not responding ({:.1} s in one frame, {what})", *ms as f64 / 1000.0),
        None => during,
    };
    // Another version that was up and idle, with nothing a crash handler caught: an update or an
    // installer most likely closed it, which skips the clean exit (#17890). Not a crash to offer.
    // Only when the journal shows it: a run that never recorded getting up, or whose journal
    // stopped recording (it may have been in a command), is still reported.
    let up = j.phase.as_ref().is_some_and(|(p, _)| p == RUNNING);
    if up && j.complete && native.is_none() && doing.is_none() && j.stuck.is_none() && was != "?" && was != build.version {
        solidcraft_geom::note!(
            "SolidCraft: {was} (started {when}) ended without a clean exit between commands; not reported, as this is {}",
            build.version
        );
        return;
    }
    let field = |k: &str| native.as_ref().and_then(|n| n.get(k)).and_then(Value::as_str).map(|v| limited(v, 300));
    // Where the handler's walk starts in the backtrace.
    let mut walk_at = 0;
    let (message, location, signature_text, backtrace) = match &native {
        Some(_) => {
            let code = field("code").unwrap_or_else(|| "?".into());
            let name = field("name").unwrap_or_else(|| "exception".into());
            let module = field("module").unwrap_or_else(|| "(unknown module)".into());
            let short = module.rsplit(['\\', '/']).next().unwrap_or(&module).to_string();
            let offset = field("offset").unwrap_or_else(|| "?".into());
            let at = format!("{short}+{offset}");
            let mut frames = vec![format!("{code} {name}{}", field("detail").map(|d| format!(" ({d})")).unwrap_or_default())];
            frames.push(format!("at {module}+{offset} (address {})", field("address").unwrap_or_else(|| "?".into())));
            if let Some(t) = native.as_ref().and_then(|n| n.get("thread")).and_then(Value::as_u64) {
                frames.push(match field("thread_name").filter(|n| !n.is_empty()) {
                    Some(n) => format!("on thread {t} ({n})"),
                    None => format!("on thread {t}"),
                });
            }
            walk_at = frames.len();
            // The handler's own walk up the stack (macOS): `module+offset symbol+offset`.
            if let Some(walk) = native.as_ref().and_then(|n| n.get("frames")).and_then(Value::as_array) {
                frames.extend(walk.iter().filter_map(Value::as_str).take(MAX_FRAMES).map(|f| limited(f, 300)));
            }
            (
                format!("SolidCraft {was} (started {when}) crashed with {name} ({code}) in {at} {during}"),
                format!("native exception in {at}"),
                format!("{code} {short} {}", startup_signature.map_or(signature_command.as_deref().unwrap_or("idle"), |(p, _)| p.as_str())),
                frames,
            )
        }
        None => (
            format!("SolidCraft {was} (started {when}) ended without a clean exit {during}"),
            match (&starting, doing) {
                (Some((p, _)), _) => format!("unclean exit during startup: {p}"),
                (None, c) => format!("unclean exit in {}", c.unwrap_or("(between commands)")),
            },
            match startup_signature {
                Some((p, _)) => format!("startup: {p}"),
                None => signature_command.unwrap_or_else(|| "idle".to_string()),
            },
            Vec::new(),
        ),
    };
    let exit: Option<ProcessExit> =
        File::open(journal.with_extension("exit.json")).ok().and_then(|f| serde_json::from_reader(f.take(128)).ok()).or_else(|| {
            // The macOS helper cannot wait on its parent. The native signal handler records the number.
            let n = native.as_ref()?;
            n.get("signal")?.as_str()?;
            Some(ProcessExit::Signal(i32::try_from(n.get("number")?.as_i64()?).ok()?))
        });
    let class = if native.is_some() { "native exception" } else { "unclean exit" };
    // The same command that ends the app on two kernels is two faults. One on solidcore keeps the
    // signature it always had.
    let route = j.kernel.as_ref().or_else(|| j.header.get("kernel")).and_then(|kernel| kernel.get("route")).and_then(Value::as_str);
    let class = match route.filter(|route| *route != "all solidcore") {
        Some(route) => format!("{class} on {route}"),
        None => class.to_owned(),
    };
    let (message, sig) = match exit {
        // The signature ignores digits in its second argument. Keep the status in the first
        // so two different exits in the same command do not get counted as the same report.
        Some(status) => (format!("{message} ({status})"), signature(&format!("{class} {status}"), &signature_text)),
        None => (message, signature(&class, &signature_text)),
    };
    // A temporary state just for this report (the app's own is not set up yet).
    let state = State {
        dir: dir.to_path_buf(),
        build: build.clone(),
        environment: Mutex::new(j.environment.clone().unwrap_or_default()),
        journal: Mutex::new(Journal {
            path: None,
            file: None,
            bytes: 0,
            full: true,
            generation: 0,
            last_doc: 0,
            kernel: None,
            header: String::new(),
            running_at: None,
            phase: None,
            phase_step: None,
            running: false,
            environment: None,
        }),
        known: Mutex::new(list(dir).into_iter().filter_map(|s| sig_of(&s.id).map(|sig| (sig, (0, s.id)))).collect()),
        written: AtomicUsize::new(0),
        started: now(),
        started_ms: now_ms(),
    };
    let mut p = Panic { message, location, thread: "(unknown)".into(), backtrace, recovered: false, on_pool: false, signature: sig };
    if let Ok(mut k) = state.known.lock()
        && let Some(e) = k.get_mut(&p.signature)
    {
        e.0 += 1;
        let (n, id) = e.clone();
        drop(k);
        bump(dir, &id, n);
        return;
    }
    // Only for a report that is written: reading the index takes a moment.
    if same_build(&j.header, build)
        && let Some(walk) = p.backtrace.get_mut(walk_at..)
    {
        name_recorded(walk);
    }
    let mut extra = from_journal(j);
    if let Some(status) = exit {
        extra.fields.insert("exit_status".into(), json!(status));
    }
    if let Some(n) = native {
        extra.fields.insert("native".into(), n);
        if dump_file.is_file() {
            extra.attach.push(("minidump".into(), dump_file, "minidump.dmp".into()));
        }
    }
    write_report(&state, "unclean_exit", Some(&p), extra);
}

// ---------------------------------------------------------------------------------------------
// Reports

struct Extra {
    command: Option<Value>,
    design: Option<Vec<u8>>,
    replay: Option<Value>,
    recent: Vec<Value>,
    base: Value,
    notes: Vec<String>,
    /// More top-level fields for the report (`startup_phase`, `native`).
    fields: serde_json::Map<String, Value>,
    /// Files moved into the report's folder: (key in `files`, source, name in the folder).
    attach: Vec<(String, PathBuf, String)>,
}

/// Design and replay from a journal: the base design (autosave or saved file) and the commands
/// since, ending with the one in flight.
fn from_journal(j: JournalRead) -> Extra {
    let mut notes = Vec::new();
    let file = j.base.get("autosave").or_else(|| j.base.get("file")).and_then(Value::as_str).map(PathBuf::from);
    let design = match &file {
        Some(f) => match fs::metadata(f) {
            Ok(m) if m.len() <= MAX_DESIGN_BYTES as u64 => fs::read(f).ok(),
            Ok(_) => {
                notes.push(format!("the design ({}) is larger than {} MB and was not copied", f.display(), MAX_DESIGN_BYTES >> 20));
                None
            }
            Err(_) => {
                notes.push(format!("the design the commands start from ({}) is gone", f.display()));
                None
            }
        },
        None => None,
    };
    let fresh = j.base.as_str() == Some("new");
    let mut commands = j.replay;
    if let Some(c) = &j.in_flight {
        commands.push(c.clone());
    }
    if j.computing && !j.complete {
        notes.push("the work on the design copy could not be reconstructed from the journal".into());
    } else if !j.complete {
        notes.push("the journal was cut short (too many or too large commands): the replay is incomplete".into());
    }
    if j.computing {
        notes.push("this command was active on a design copy when the process stopped".into());
    }
    let replay = (design.is_some() || fresh) && j.complete && !commands.is_empty();
    if !j.computing && j.base.as_str() == Some("unknown") {
        notes.push("the design changed outside commands before this; it cannot be rebuilt from the journal".into());
    }
    let mut fields = serde_json::Map::new();
    // Which run it was: the log the app keeps finds the run's own lines by them.
    let pid = j.header.get("pid").and_then(Value::as_u64);
    let start = j.header.get("start").and_then(Value::as_str);
    if pid.is_some() || start.is_some() {
        fields.insert("run".into(), json!({ "pid": pid, "start": start }));
    }
    if let Some((p, ms)) = j.phase.filter(|(p, _)| p != RUNNING) {
        fields.insert("startup_phase".into(), json!({ "step": p, "ms": ms }));
    }
    if let Some((what, ms)) = j.stuck {
        fields.insert("window_stuck".into(), json!({ "in": what, "ms": ms }));
    }
    // The kernel of the design it worked on, else the one the run that crashed had, not this run's.
    if let Some(kernel) = j.kernel.as_ref().or_else(|| j.header.get("kernel")) {
        fields.insert("kernel".into(), kernel.clone());
    }
    // A command since the base, such as opening a design, put it on another.
    if j.base_kernel != j.kernel
        && let Some(kernel) = j.base_kernel.as_ref().or_else(|| j.header.get("kernel"))
    {
        fields.insert("base_kernel".into(), kernel.clone());
    }
    Extra {
        // A copy may have opened a file the live design never knew about. Its exact command
        // is available in the local replay; the report that can be shared needs only the ID.
        command: if j.computing { j.in_flight.map(|c| json!({"command": c.get("command")})) } else { j.in_flight },
        design,
        replay: replay.then(|| match j.ids {
            Some(ids) => json!({ "commands": commands, "ids": ids }),
            None => json!({ "commands": commands }),
        }),
        recent: j.recent,
        base: j.base,
        notes,
        fields,
        attach: Vec::new(),
    }
}

fn write_from_journal(state: &State, kind: &str, p: Option<&Panic>) -> Option<String> {
    let j = read_live_journal(state);
    let extra = from_journal(j);
    write_report(state, kind, p, extra)
}

fn write_report(state: &State, kind: &str, p: Option<&Panic>, extra: Extra) -> Option<String> {
    let sig = p.map_or(0, |p| p.signature);
    if let Ok(mut k) = state.known.lock() {
        if let Some(e) = k.get_mut(&sig) {
            e.0 += 1;
            return None;
        }
        if state.written.load(Ordering::SeqCst) >= MAX_NEW_PER_SESSION {
            return None;
        }
        state.written.fetch_add(1, Ordering::SeqCst);
        let t = now();
        let id = format!("{}-{sig:016x}", stamp(t));
        k.insert(sig, (0, id.clone()));
        drop(k);
        let folder = state.dir.join(&id);
        fs::create_dir_all(&folder).ok()?;
        let mut files = serde_json::Map::new();
        let mut notes = extra.notes;
        if let Some(call) = solidcraft_kernel::native_call_in_flight() {
            notes.push(format!("native kernel call in flight: {call}"));
        }
        if let Some(d) = &extra.design {
            if d.len() <= MAX_DESIGN_BYTES {
                let name = format!("design.{}", solidcraft_io::DESIGN_EXT);
                if solidcraft_io::write_atomic(&folder.join(&name), d, false).is_ok() {
                    files.insert("design".into(), json!(name));
                }
            } else {
                notes.push(format!("the design is larger than {} MB and was not copied", MAX_DESIGN_BYTES >> 20));
            }
        }
        if let Some(r) = &extra.replay
            && let Ok(b) = serde_json::to_vec_pretty(r)
            && solidcraft_io::write_atomic(&folder.join("replay.json"), &b, false).is_ok()
        {
            files.insert("replay".into(), json!("replay.json"));
        }
        for (key, from, name) in &extra.attach {
            let to = folder.join(name);
            if fs::rename(from, &to).is_ok() || fs::copy(from, &to).is_ok() {
                files.insert(key.clone(), json!(name));
            }
        }
        let reproduce = match (files.contains_key("replay"), files.contains_key("design")) {
            (true, true) => Some(format!("solidcraft-cli crashes replay {id}")),
            (true, false) => Some(format!("solidcraft-cli crashes replay {id}  (starts from a new design)")),
            _ => None,
        };
        let environment = state.environment.lock().map(|e| e.clone()).unwrap_or_default();
        let mut report = json!({
            "format": FORMAT,
            "id": id,
            "kind": kind,
            "signature": format!("{sig:016x}"),
            "count": 1,
            "first_seen": utc(t),
            "last_seen": utc(t),
            "app": { "version": state.build.version, "commit": state.build.commit, "built": state.build.built },
            "system": { "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "environment": environment },
            "session": { "uptime_s": t.saturating_sub(state.started) },
            "message": p.map(|p| p.message.clone()),
            "location": p.map(|p| p.location.clone()),
            "thread": p.map(|p| p.thread.clone()),
            "backtrace": p.map(|p| p.backtrace.clone()).unwrap_or_default(),
            "command": extra.command,
            "base": extra.base,
            "recent_commands": extra.recent,
            "files": files,
            "reproduce": reproduce,
            "notes": notes,
        });
        if let Some(r) = report.as_object_mut() {
            for (k, v) in extra.fields {
                r.entry(k).or_insert(v);
            }
            // Which kernel made the bodies (the design's own; the crashed run's, from its journal,
            // when it was an earlier run), so triage replays on the route the report names.
            r.entry("kernel").or_insert_with(|| serde_json::to_value(solidcraft_kernel::kernel_route()).unwrap_or(Value::Null));
        }
        let bytes = serde_json::to_vec_pretty(&report).ok()?;
        solidcraft_io::write_atomic(&folder.join("report.json"), &bytes, false).ok()?;
        prune(&state.dir, t);
        return Some(id);
    }
    None
}

/// Add `n` repeats to a report.
fn bump(dir: &Path, id: &str, n: u64) {
    if !valid_id(id) || n == 0 {
        return;
    }
    let path = dir.join(id).join("report.json");
    let Some(mut v) = read_report_file(&path) else { return };
    let count = v.get("count").and_then(Value::as_u64).unwrap_or(1).saturating_add(n);
    v["count"] = json!(count);
    v["last_seen"] = json!(utc(now()));
    if let Ok(b) = serde_json::to_vec_pretty(&v) {
        let _ = solidcraft_io::write_atomic(&path, &b, false);
    }
}

fn read_report_file(path: &Path) -> Option<Value> {
    let f = File::open(path).ok()?;
    let mut s = String::new();
    f.take(4 << 20).read_to_string(&mut s).ok()?;
    serde_json::from_str(&s).ok().filter(Value::is_object)
}

fn sig_of(id: &str) -> Option<u64> {
    id.rsplit('-').next().and_then(|h| u64::from_str_radix(h, 16).ok())
}

/// Seconds since 1970 at which report `id` was made (from its folder's time).
fn report_time(dir: &Path, id: &str) -> u64 {
    fs::metadata(dir.join(id).join("report.json"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn folder_bytes(p: &Path) -> u64 {
    fs::read_dir(p).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()
}

/// Report folders in `dir`, oldest first.
fn report_ids(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| valid_id(n) && n != "sessions" && sig_of(n).is_some() && n.len() == 32)
        .take(1000)
        .collect();
    v.sort();
    v
}

/// Keep the reports within the limits: drop expired ones, then recovered kernel panics, then the
/// oldest, until at most [`MAX_REPORTS`] and [`MAX_TOTAL_BYTES`] remain.
pub fn prune(dir: &Path, now_secs: u64) {
    let ids = report_ids(dir);
    let mut keep: Vec<(String, bool, u64)> = Vec::new();
    for id in ids {
        let folder = dir.join(&id);
        let t = report_time(dir, &id);
        if (t > 0 && now_secs.saturating_sub(t) > MAX_AGE_DAYS * 86_400) || !folder.join("report.json").is_file() {
            let _ = fs::remove_dir_all(&folder);
            continue;
        }
        let recovered = read_report_file(&folder.join("report.json"))
            .and_then(|v| v.get("kind").and_then(Value::as_str).map(|k| k == "kernel_panic_recovered" || k == "device_lost_recovered"))
            .unwrap_or(false);
        keep.push((id, recovered, folder_bytes(&folder)));
    }
    let over = |k: &[(String, bool, u64)]| k.len() > MAX_REPORTS || k.iter().map(|e| e.2).sum::<u64>() > MAX_TOTAL_BYTES;
    while over(&keep) {
        let i = keep.iter().position(|e| e.1).unwrap_or(0);
        if i >= keep.len() {
            break;
        }
        let (id, _, _) = keep.remove(i);
        let _ = fs::remove_dir_all(dir.join(id));
    }
}

/// The reports in `dir`, newest first.
pub fn list(dir: &Path) -> Vec<Summary> {
    let mut out: Vec<Summary> = report_ids(dir)
        .into_iter()
        .rev()
        .filter_map(|id| {
            let folder = dir.join(&id);
            let v = read_report_file(&folder.join("report.json"))?;
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            Some(Summary {
                kind: s("kind"),
                time: s("first_seen"),
                message: limited(&s("message"), 300),
                command: v.get("command").and_then(|c| c.get("command")).and_then(Value::as_str).map(str::to_string),
                count: v.get("count").and_then(Value::as_u64).unwrap_or(1),
                version: v.get("app").and_then(|a| a.get("version")).and_then(Value::as_str).unwrap_or_default().to_string(),
                path: folder.to_string_lossy().into_owned(),
                replayable: folder.join("replay.json").is_file(),
                renderer: v
                    .get("system")
                    .and_then(|s| s.get("environment"))
                    .and_then(Value::as_str)
                    .filter(|e| !e.is_empty())
                    .map(|e| limited(e, 500)),
                graphics_failure: graphics_failure(&v),
                id,
            })
        })
        .collect();
    out.truncate(MAX_REPORTS * 2);
    out
}

/// One report's `report.json`, with the paths of its files.
pub fn read(dir: &Path, id: &str) -> std::result::Result<Value, String> {
    if !valid_id(id) {
        return Err(format!("no crash report `{id}`"));
    }
    let folder = dir.join(id);
    let mut v = read_report_file(&folder.join("report.json")).ok_or_else(|| format!("no crash report `{id}`"))?;
    v["path"] = json!(folder.to_string_lossy());
    // Reports from earlier releases hold `design.solidcraft`.
    if let Some(design) = solidcraft_io::DESIGN_EXTS.iter().map(|ext| folder.join(format!("design.{ext}"))).find(|p| p.is_file()) {
        v["design_path"] = json!(design.to_string_lossy());
    }
    for (k, f) in [("replay_path", "replay.json"), ("minidump_path", "minidump.dmp")] {
        if folder.join(f).is_file() {
            v[k] = json!(folder.join(f).to_string_lossy());
        }
    }
    Ok(v)
}

/// Delete one report, or all of them.
pub fn clear(dir: &Path, id: Option<&str>) -> usize {
    let ids = match id {
        Some(i) if valid_id(i) && report_ids(dir).iter().any(|r| r == i) => vec![i.to_string()],
        Some(_) => Vec::new(),
        None => report_ids(dir),
    };
    ids.iter().filter(|i| fs::remove_dir_all(dir.join(i)).is_ok()).count()
}

#[cfg(test)]
#[path = "crash_tests.rs"]
mod tests;
