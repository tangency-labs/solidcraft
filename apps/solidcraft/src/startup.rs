//! Getting the window open, whatever state the settings folder or the graphics device is in
//! (docs/book/src/guide/troubleshooting.md).
//!
//! - **Settings that don't read** (`app.ron`, `graphics.json`): moved aside as
//!   `<name>.bad-<time>` and the app starts with defaults, instead of a newer or damaged file
//!   being dropped silently or stopping the start.
//! - **Launches that die before the window is up**: a marker file counts them; after two in a
//!   row the next launch starts in safe mode by itself. A launch still starting is not one of
//!   them (`begin_launch`).
//! - **Safe mode** (`--safe-mode` or `SOLIDCRAFT_SAFE_MODE=1`): default settings (the saved ones
//!   are left untouched), no recovery offer, the software renderer and CPU meshing.
//! - **Safe graphics mode** (`SafeGraphics`): after a launch that failed to come up or lost its
//!   graphics device, or when Preferences asks for it, the next launch runs on the software
//!   renderer (wgpu's fallback adapter), with no anti-aliasing and no optional effects.
//! - **A renderer that cannot start**: the launch starts once more on the software renderer
//!   (`SOLIDCRAFT_RENDERER=cpu`). An explicit `WGPU_BACKEND` fails cleanly without switching.
//!   When that fails too, a message box shows the error.
//! - Otherwise the window's graphics are eframe's and wgpu's own: wgpu picks the backend and the
//!   adapter, unless Preferences › Graphics or `WGPU_BACKEND` names the API.

use std::path::{Path, PathBuf};

/// The environment variable that starts safe mode (any value but `0` or empty).
pub const SAFE_MODE_ENV: &str = "SOLIDCRAFT_SAFE_MODE";
/// `SOLIDCRAFT_RENDERER=cpu` picks the software renderer (WARP, lavapipe, llvmpipe).
pub const RENDERER_ENV: &str = "SOLIDCRAFT_RENDERER";
/// Consecutive launches that died before the window was up, after which safe mode starts.
pub const FAILED_STARTS_FOR_SAFE_MODE: u32 = 2;
const MARKER: &str = "starting";

/// Explicit application-settings isolation for side-by-side builds and native UI
/// acceptance. A supplied invalid path refuses startup rather than falling back
/// to the user's ordinary settings. No directory is read or created here.
pub fn settings_directory(override_path: Option<&std::ffi::OsStr>, default: Option<PathBuf>) -> Result<Option<PathBuf>, String> {
    match override_path {
        None => Ok(default),
        Some(raw) => {
            let path = PathBuf::from(raw);
            if raw.is_empty() || !path.is_absolute() {
                return Err("SOLIDCRAFT_SETTINGS_DIR must be a nonempty absolute directory path".into());
            }
            if path.exists() && !path.is_dir() {
                return Err("SOLIDCRAFT_SETTINGS_DIR names a file, not a directory".into());
            }
            Ok(Some(path))
        }
    }
}

/// Whether an environment value switches something on.
pub fn env_on(v: Option<&str>) -> bool {
    v.map(str::trim).is_some_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

/// Whether `SOLIDCRAFT_RENDERER` asks for the software renderer.
pub fn cpu_renderer_env(v: Option<&str>) -> bool {
    v.map(str::trim).is_some_and(|v| v.eq_ignore_ascii_case("cpu") || v.eq_ignore_ascii_case("software"))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Move `path` aside as `<name>.bad-<time>` (kept for a bug report); returns where it went.
pub fn back_up(path: &Path) -> std::io::Result<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "settings".into());
    let mut to = path.with_file_name(format!("{name}.bad-{}", unix_now()));
    let mut n = 1;
    while to.exists() && n < 100 {
        to = path.with_file_name(format!("{name}.bad-{}-{n}", unix_now()));
        n += 1;
    }
    std::fs::rename(path, &to)?;
    Ok(to)
}

/// Whether eframe's `app.ron` reads, with the preferences inside it.
fn app_ron_reads(text: &str, prefs_keys: &[&str]) -> bool {
    let Ok(kv) = ron::from_str::<std::collections::HashMap<String, String>>(text) else { return false };
    prefs_keys.iter().filter_map(|k| kv.get(*k)).all(|p| serde_json::from_str::<serde_json::Value>(p).is_ok_and(|v| v.is_object()))
}

/// Check the settings files in `dir` before anything reads them: one that doesn't read is moved
/// aside (the app then starts with defaults for it). Returns a line per file moved.
pub fn check_settings(dir: &Path, prefs_keys: &[&str]) -> Vec<String> {
    let mut notes = Vec::new();
    let mut check = |name: &str, reads: &dyn Fn(&str) -> bool| {
        let path = dir.join(name);
        let Ok(bytes) = std::fs::read(&path) else { return };
        let ok = std::str::from_utf8(&bytes).is_ok_and(|t| t.trim().is_empty() || reads(t));
        if ok {
            return;
        }
        match back_up(&path) {
            Ok(to) => {
                log::warn!("settings: {} did not read; moved to {}", path.display(), to.display());
                notes.push(format!("{name} could not be read and was moved to {}; defaults are used.", to.display()));
            }
            Err(e) => log::warn!("settings: {} did not read and could not be moved: {e}", path.display()),
        }
    };
    check("app.ron", &|t| app_ron_reads(t, prefs_keys));
    check("graphics.json", &|t| serde_json::from_str::<serde_json::Value>(t).is_ok_and(|v| v.is_object()));
    notes
}

/// A launch begins: count it in the marker in `dir`. Returns how many launches before this one
/// died before their window was up.
pub fn begin(dir: &Path) -> u32 {
    let marker = dir.join(MARKER);
    let before = std::fs::read_to_string(&marker).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0).min(1000);
    if std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(&marker, (before + 1).to_string());
    }
    before
}

/// Locked by a launch from its start until its graphics are proved or it ends; the system lets go
/// of it when the process dies.
const LAUNCH_LOCK: &str = "starting.lock";
/// How long another launch that still runs counts as starting. After it that launch is taken for
/// one that hangs, and starting again is how to get the software renderer.
const STILL_STARTING: std::time::Duration = std::time::Duration::from_secs(30);
/// How long a launch that finds the lock held waits before it reads the other launch's time and
/// marker, which that one writes right after it takes the lock.
const LOCK_SETTLES: std::time::Duration = std::time::Duration::from_millis(100);

/// What a launch finds of the launches before it ([`begin_launch`]).
#[derive(Debug, Default)]
pub struct Launch {
    /// How many launches in a row before this one died before their window was up.
    pub failed_starts: u32,
    /// Another launch is still starting (#44712): the start marker and the records in
    /// `graphics.json` are that launch's, so this one leaves them alone.
    pub beside: bool,
    lock: Option<std::fs::File>,
}

/// A launch begins, as [`begin`], unless another one is still starting beside it: that one has not
/// failed, so it is not counted, and this launch leaves no marker. `again`: this launch follows one
/// that crashed, which may not be quite gone yet.
pub fn begin_launch(dir: &Path, again: bool) -> Launch {
    begin_launch_after(dir, again, || std::thread::sleep(LOCK_SETTLES))
}

/// [`begin_launch`], which waits with `settle` for the launch that holds the lock.
fn begin_launch_after(dir: &Path, again: bool, settle: impl FnOnce()) -> Launch {
    let path = dir.join(LAUNCH_LOCK);
    let _ = std::fs::create_dir_all(dir);
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).ok();
    let lock = match file.as_ref().map(std::fs::File::try_lock) {
        Some(Ok(())) => file,
        Some(Err(std::fs::TryLockError::WouldBlock)) if !again && held_by_a_start(&path, settle) => {
            let marker = std::fs::read_to_string(dir.join(MARKER)).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0);
            // The launch still starting counted itself.
            return Launch { failed_starts: marker.saturating_sub(1).min(1000), beside: true, lock: None };
        }
        // No lock to be had here: every launch is counted.
        _ => None,
    };
    if let Some(lock) = &lock {
        let _ = lock.set_modified(std::time::SystemTime::now());
    }
    Launch { failed_starts: begin(dir), beside: false, lock }
}

/// Whether the launch holding the lock at `path` is still starting ([`STILL_STARTING`]), once it has
/// written its time and its marker.
fn held_by_a_start(path: &Path, settle: impl FnOnce()) -> bool {
    settle();
    began_within(path, STILL_STARTING)
}

/// Whether the launch holding the lock at `path` began less than `limit` ago. A time ahead of the
/// clock (set back since) says nothing, so it is no.
fn began_within(path: &Path, limit: std::time::Duration) -> bool {
    std::fs::metadata(path).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age < limit))
}

/// The lock of this process's launch, held until [`launch_over`].
static LAUNCH: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);

impl Launch {
    /// Keep the lock for the process, until [`launch_over`].
    pub fn hold(&mut self) {
        *LAUNCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = self.lock.take();
    }
}

/// How this launch went is known, or it ends (before it starts the next one): it is no longer one
/// that is still starting.
pub fn launch_over() {
    if let Some(lock) = LAUNCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
        let _ = lock.unlock();
    }
}

/// The window is up: this launch did not fail to start.
pub fn started(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(MARKER));
}

/// The window closed while the app was still starting (behind its starting page, #1210). A close
/// the user asked for is not a failed start: the marker goes, so closing a couple of launches early
/// cannot put the next one in safe mode. A close the app made itself (its graphics device was lost
/// and it starts again) keeps the marker: that start did fail.
pub fn closed_while_starting(dir: &Path, by_user: bool) {
    if by_user {
        started(dir);
    }
}

/// A saved backend change that this launch is trying. Keep this value until the first
/// frame is presented, so only this launch's matching attempt can be confirmed or reverted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendAttempt {
    pub requested: String,
    pub previous: String,
}

/// The backend to use before creating any graphics device, with any pending recovery notice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackendLaunch {
    pub backend: Option<String>,
    pub attempt: Option<BackendAttempt>,
    pub note: Option<String>,
}

type GraphicsSettings = serde_json::Map<String, serde_json::Value>;
const BACKEND_TRIAL: &str = "backend_trial";
const MAX_BACKEND_PREFERENCE_BYTES: usize = 256;

/// Read only object-shaped settings. A missing or empty file means defaults; other failures
/// are reported so the caller can use its safe renderer without overwriting unreadable data.
fn read_backend_settings(path: &Path) -> Result<GraphicsSettings, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(GraphicsSettings::new()),
        Err(error) => return Err(format!("could not read graphics settings: {error}")),
    };
    if text.trim().is_empty() {
        return Ok(GraphicsSettings::new());
    }
    serde_json::from_str(&text).map_err(|error| format!("could not read graphics settings: {error}"))
}

/// The attempt marker and backend are written together: a crash must leave a whole old or
/// new record, never a selected API whose recovery data was only partly written.
fn write_backend_settings(path: &Path, graphics: &GraphicsSettings) -> Result<(), String> {
    let bytes = serde_json::to_vec(graphics).map_err(|error| format!("could not encode graphics settings: {error}"))?;
    solidcraft_engine::io::safe_write::write_atomic(path, &bytes, false).map_err(|error| format!("could not save graphics settings: {error}"))
}

/// UI choices are single API names. The previous value remains verbatim, including legacy
/// comma lists and blanks, because startup already knows how to interpret those preferences.
fn backend_trial(graphics: &GraphicsSettings) -> Option<(BackendAttempt, bool)> {
    let trial = graphics.get(BACKEND_TRIAL)?.as_object()?;
    let requested = trial.get("requested")?.as_str()?;
    if !matches!(requested, "auto" | "dx12" | "vulkan" | "gl" | "metal") {
        return None;
    }
    let previous = trial.get("previous")?.as_str()?;
    if previous.len() > MAX_BACKEND_PREFERENCE_BYTES {
        return None;
    }
    let started = trial.get("started")?.as_bool()?;
    Some((BackendAttempt { requested: requested.into(), previous: previous.into() }, started))
}

/// Describe a restored choice using the same catalog as the Graphics preferences page.
pub(super) fn backend_reverted_note(requested: &str, previous: &str) -> String {
    let requested = solidcraft_ui_egui::prefs::graphics_backend_label(requested);
    let previous = solidcraft_ui_egui::prefs::graphics_backend_label(previous);
    solidcraft_ui_egui::tr!("prefs.graphics_api_start_reverted", requested = &requested, previous = &previous)
}

/// Prepare a UI-selected API before any adapter is opened. Safe mode, an explicit environment
/// override and process-local fallback launches pass `false` and leave the attempt untouched.
/// An interrupted attempt restores its previous API. A new attempt is returned only after its
/// started marker reaches disk; any I/O error must make the caller avoid the requested API.
pub fn prepare_backend_start(path: &Path, allow_trial: bool) -> Result<BackendLaunch, String> {
    prepare_backend_launch(read_backend_settings(path)?, allow_trial, |graphics| write_backend_settings(path, graphics))
}

/// The backend for a launch beside one that is still starting. A choice not confirmed yet is the
/// other launch's to try, so this one takes the API before it; the settings stay as they are.
pub fn backend_beside(path: &Path) -> Result<BackendLaunch, String> {
    let mut graphics = read_backend_settings(path)?;
    if let Some(trial) = graphics.get_mut(BACKEND_TRIAL).and_then(serde_json::Value::as_object_mut) {
        trial.insert("started".into(), serde_json::Value::Bool(true));
    }
    let launch = prepare_backend_launch(graphics, true, |_| Ok(()))?;
    Ok(BackendLaunch { backend: launch.backend, ..Default::default() })
}

/// Separate the state transition from persistence so a refused marker write is testable
/// without depending on the test user's filesystem permissions.
fn prepare_backend_launch(
    mut graphics: GraphicsSettings,
    allow_trial: bool,
    save: impl FnOnce(&GraphicsSettings) -> Result<(), String>,
) -> Result<BackendLaunch, String> {
    let backend = graphics.get("backend").and_then(serde_json::Value::as_str).map(str::to_string);
    let mut launch = BackendLaunch { backend, ..Default::default() };
    if !allow_trial || !graphics.contains_key(BACKEND_TRIAL) {
        return Ok(launch);
    }
    let parsed = backend_trial(&graphics);
    let requested = graphics.get(BACKEND_TRIAL).and_then(|trial| trial.get("requested")).and_then(serde_json::Value::as_str);
    if requested.is_some() && requested != launch.backend.as_deref() {
        // Another edit replaced the selected API; stale recovery data cannot undo that edit.
        graphics.remove(BACKEND_TRIAL);
    } else if let Some((attempt, started)) = parsed {
        if attempt.requested == attempt.previous {
            graphics.remove(BACKEND_TRIAL);
        } else if started {
            graphics.insert("backend".into(), serde_json::Value::String(attempt.previous.clone()));
            graphics.remove(BACKEND_TRIAL);
            launch.backend = Some(attempt.previous.clone());
            launch.note = Some(backend_reverted_note(&attempt.requested, &attempt.previous));
        } else {
            let trial = graphics
                .get_mut(BACKEND_TRIAL)
                .and_then(serde_json::Value::as_object_mut)
                .ok_or_else(|| "graphics backend attempt changed before it could start".to_string())?;
            trial.insert("started".into(), serde_json::Value::Bool(true));
            launch.attempt = Some(attempt);
        }
    } else {
        // A damaged guard must not turn a protected API into an unguarded attempt. Prefer its
        // intact previous value; otherwise use Automatic, preserving the other graphics keys.
        let previous = graphics
            .get(BACKEND_TRIAL)
            .and_then(|trial| trial.get("previous"))
            .and_then(serde_json::Value::as_str)
            .filter(|value| value.len() <= MAX_BACKEND_PREFERENCE_BYTES)
            .unwrap_or("auto")
            .to_string();
        launch.note = Some(backend_reverted_note(launch.backend.as_deref().unwrap_or("auto"), &previous));
        graphics.insert("backend".into(), serde_json::Value::String(previous.clone()));
        graphics.remove(BACKEND_TRIAL);
        launch.backend = Some(previous);
    }
    save(&graphics)?;
    Ok(launch)
}

/// Only a matching, started attempt still owning the saved backend may change recovery state.
/// A newer preference edit is left alone, including a newly pending attempt at the same API.
fn finish_backend_start(path: &Path, attempt: &BackendAttempt, revert: bool) -> Result<(), String> {
    let mut graphics = read_backend_settings(path)?;
    let matches = backend_trial(&graphics).is_some_and(|(saved, started)| started && saved == *attempt)
        && graphics.get("backend").and_then(serde_json::Value::as_str) == Some(attempt.requested.as_str());
    if !matches {
        return Ok(());
    }
    graphics.remove(BACKEND_TRIAL);
    if revert {
        graphics.insert("backend".into(), serde_json::Value::String(attempt.previous.clone()));
    }
    write_backend_settings(path, &graphics)
}

/// Keep a backend only after the window has presented its first frame. Handled startup
/// failures must call `rollback_backend_start` instead, even if the ordinary crash marker clears.
pub fn confirm_backend_start(path: &Path, attempt: &BackendAttempt) -> Result<(), String> {
    finish_backend_start(path, attempt, false)
}

/// A handled window-start failure restores the previous backend before the host retries.
/// Reading fresh settings and matching the attempt avoids erasing a later preference edit.
pub fn rollback_backend_start(path: &Path, attempt: &BackendAttempt) -> Result<(), String> {
    finish_backend_start(path, attempt, true)
}

/// `graphics.json`'s record of how full-graphics launches went (safe graphics mode).
pub const SAFE_GRAPHICS: &str = "safe_graphics";
/// Full-graphics launches in a row that failed, after which safe graphics mode stays on until
/// the user asks for full graphics again, or the app or a graphics driver changes (#24655).
pub const FAILED_FULL_LAUNCHES_FOR_STICKY: u32 = 2;
/// How long a full-graphics launch runs after "app up" without losing its device before the
/// failures before it are forgotten.
pub const FULL_GRAPHICS_PROOF: std::time::Duration = std::time::Duration::from_secs(60);

/// Safe graphics mode: what the next launches do after a launch that failed to come up or lost
/// its graphics device (`graphics.json`'s `safe_graphics`). Safe graphics is the plain path
/// v0.1.0 had: wgpu's own backend choice with no API order or retries, no anti-aliasing,
/// 24-bit depth, CPU meshing, and no ambient occlusion, blur, studio shading or path tracer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SafeGraphics {
    /// Full-graphics launches in a row that failed. Cleared by a full launch that runs
    /// [`FULL_GRAPHICS_PROOF`] after "app up" without losing its device.
    pub failures: u32,
    /// A full-graphics launch is under way and has neither proved itself nor closed normally.
    pub trial: bool,
    /// [`FAILED_FULL_LAUNCHES_FOR_STICKY`] failures: safe until the user asks for full graphics.
    pub sticky: bool,
    /// The user asked for safe graphics for the next launch only (Preferences › Graphics).
    pub next: bool,
    /// The last launch ran in safe graphics mode: its failure is not a full-graphics one.
    pub last_safe: bool,
    /// The graphics API an earlier full-graphics launch noted (`vulkan`, `dx12`, `gl`, `metal`).
    /// Kept so the record reads and writes as before; nothing chooses by it any more.
    pub backend: Option<String>,
    /// The app build and graphics drivers the failures were counted on ([`Self::for_build`]).
    /// `None` in a record written by 0.52.0 or older, which kept them for good.
    pub build: Option<String>,
}

/// Why a launch is in safe graphics mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafeGraphicsReason {
    /// Preferences › Graphics › Start in safe graphics mode (this launch only), or `--safe-mode`.
    Asked,
    /// The last launch failed to come up or lost its graphics device.
    Failed,
    /// Two full-graphics launches in a row failed.
    Sticky,
}

impl SafeGraphics {
    /// The record in `graphics`; anything missing or of the wrong type reads as its default.
    pub fn read(graphics: &GraphicsSettings) -> Self {
        let Some(record) = graphics.get(SAFE_GRAPHICS).and_then(serde_json::Value::as_object) else { return Self::default() };
        let flag = |key: &str| record.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
        let failures = record.get("failures").and_then(serde_json::Value::as_u64).map_or(0, |n| n.min(1000) as u32);
        let backend = record
            .get("backend")
            .and_then(serde_json::Value::as_str)
            .filter(|b| matches!(*b, "vulkan" | "dx12" | "gl" | "metal"))
            .map(str::to_string);
        let build = record.get("build").and_then(serde_json::Value::as_str).map(|b| b.chars().take(1024).collect());
        Self { failures, trial: flag("trial"), sticky: flag("sticky"), next: flag("next"), last_safe: flag("last_safe"), backend, build }
    }

    /// Put the record in `graphics`, leaving every other setting as it was.
    pub fn write(&self, graphics: &mut GraphicsSettings) {
        graphics.insert(
            SAFE_GRAPHICS.into(),
            serde_json::json!({
                "failures": self.failures,
                "trial": self.trial,
                "sticky": self.sticky,
                "next": self.next,
                "last_safe": self.last_safe,
                "backend": self.backend,
                "build": self.build,
            }),
        );
    }

    /// The launch's app build and graphics drivers (`build`: version, commit and
    /// `gpu_probe::drivers_fingerprint`). Failures counted on another build or other drivers, or
    /// in a record from before builds were kept, say nothing about this one: they are forgotten,
    /// so an update tries the graphics driver again instead of staying on the software renderer
    /// for good (#24655: Intel GPUs that failed under Vulkan on 0.49 to 0.51 stayed on WARP on
    /// 0.52, which starts them on Direct3D 12). The start-up test (`gpu_probe`) still guards that
    /// first full-graphics launch. Returns the failures forgotten and whether they had stuck.
    pub fn for_build(&mut self, build: &str) -> Option<(u32, bool)> {
        if self.build.as_deref() == Some(build) {
            return None;
        }
        let forgotten = (self.failures > 0 || self.sticky || self.trial).then_some((self.failures, self.sticky));
        self.build = Some(build.to_string());
        self.failures = 0;
        self.sticky = false;
        self.trial = false;
        self.last_safe = false;
        forgotten
    }

    /// A launch begins. `previous_failed`: the last launch did not reach "app up" (the start
    /// marker) or closed because its graphics device was lost. `tracked`: this launch's outcome
    /// counts (not one driven over the control channel, which tools end at will). `forced`:
    /// safe mode was asked for on the command line or by the environment.
    ///
    /// Returns why this launch is in safe graphics mode, or `None` for full graphics; the
    /// record is updated for the launch (save it before any graphics device is created).
    ///
    /// A launch beside one that is still starting asks [`Self::beside`] instead.
    pub fn begin(&mut self, previous_failed: bool, tracked: bool, forced: bool) -> Option<SafeGraphicsReason> {
        let failed = tracked && (self.trial || previous_failed);
        if failed && !self.last_safe {
            self.failures = self.failures.saturating_add(1).min(1000);
        }
        if self.failures >= FAILED_FULL_LAUNCHES_FOR_STICKY && failed {
            self.sticky = true;
        }
        let reason = if self.sticky {
            Some(SafeGraphicsReason::Sticky)
        } else if failed {
            Some(SafeGraphicsReason::Failed)
        } else if self.next || forced {
            Some(SafeGraphicsReason::Asked)
        } else {
            None
        };
        // Asked for once: the launch after this one is full graphics again.
        self.next = false;
        self.last_safe = reason.is_some();
        self.trial = reason.is_none() && tracked;
        reason
    }

    /// Why a launch beside one that is still starting is in safe graphics mode, or `None` for full
    /// graphics. The record is the other launch's and stays as it is: when a failure put that launch
    /// in safe graphics mode, the same failure puts this one there, unless its outcome does not count (`tracked`, as in
    /// [`Self::begin`]).
    pub fn beside(&self, previous_failed: bool, tracked: bool, forced: bool) -> Option<SafeGraphicsReason> {
        if self.sticky {
            Some(SafeGraphicsReason::Sticky)
        } else if tracked && (previous_failed || (self.last_safe && self.failures > 0)) {
            Some(SafeGraphicsReason::Failed)
        } else {
            forced.then_some(SafeGraphicsReason::Asked)
        }
    }

    /// A full-graphics launch ran [`FULL_GRAPHICS_PROOF`] after "app up" without losing its
    /// device: the failures before it are forgotten.
    pub fn proved(&mut self) {
        self.failures = 0;
        self.trial = false;
    }

    /// A full-graphics launch closed normally before proving itself: not a failure, but the
    /// failures before it are kept.
    pub fn closed_normally(&mut self) {
        self.trial = false;
    }

    /// A full-graphics launch lost its graphics device: whenever the next launch comes, it
    /// counts this one as failed, even after the proof.
    pub fn lost_device(&mut self) {
        self.trial = true;
    }
}

/// Why this launch is in safe graphics mode, for the log a problem report attaches (#24655: the
/// reports showed the software renderer picked with nothing in the log to say why).
/// `failures`: the record's full-graphics failures on this build; `failed_starts`: launches in a
/// row that stopped before the window opened; `after_driver_loss`: the last one lost its device.
pub fn safe_graphics_why(reason: SafeGraphicsReason, failures: u32, failed_starts: u32, after_driver_loss: bool) -> String {
    match reason {
        SafeGraphicsReason::Asked => "safe graphics mode was asked for (Preferences › Graphics or --safe-mode)".into(),
        SafeGraphicsReason::Sticky => format!(
            "safe graphics mode stays on: {failures} full-graphics launches of this build failed (Try full graphics, an update or a new graphics driver tries the driver again)"
        ),
        SafeGraphicsReason::Failed if after_driver_loss => "safe graphics mode for this launch: the last one lost its graphics device".into(),
        SafeGraphicsReason::Failed if failed_starts > 0 => {
            format!("safe graphics mode for this launch: the last {failed_starts} launch(es) stopped before the window opened")
        }
        SafeGraphicsReason::Failed => {
            "safe graphics mode for this launch: the last full-graphics launch ended within a minute without closing normally".into()
        }
    }
}

/// `graphics.json`'s safe graphics record at `path`, only read.
pub fn read_safe_graphics(path: &Path) -> Result<SafeGraphics, String> {
    read_backend_settings(path).map(|graphics| SafeGraphics::read(&graphics))
}

/// Read, change and save `graphics.json`'s safe graphics record at `path`. Unreadable settings
/// are left alone.
pub fn update_safe_graphics<T>(path: &Path, change: impl FnOnce(&mut SafeGraphics) -> T) -> Result<T, String> {
    let mut graphics = read_backend_settings(path)?;
    let mut record = SafeGraphics::read(&graphics);
    let out = change(&mut record);
    record.write(&mut graphics);
    write_backend_settings(path, &graphics)?;
    Ok(out)
}

/// The software adapter among `adapters` (WARP on Windows, lavapipe or llvmpipe elsewhere), else
/// the first one that can draw to `surface`.
pub fn pick_cpu_adapter(adapters: &[eframe::wgpu::Adapter], surface: Option<&eframe::wgpu::Surface<'_>>) -> Result<eframe::wgpu::Adapter, String> {
    let fits = |a: &&eframe::wgpu::Adapter| surface.is_none_or(|s| a.is_surface_supported(s));
    adapters
        .iter()
        .filter(fits)
        .find(|a| a.get_info().device_type == eframe::wgpu::DeviceType::Cpu)
        .or_else(|| adapters.iter().find(fits))
        .cloned()
        .ok_or_else(|| {
            let names: Vec<String> = adapters.iter().map(|a| format!("{} ({:?})", a.get_info().name, a.get_info().backend)).collect();
            format!("no graphics adapter can draw the window (found: {})", if names.is_empty() { "none".into() } else { names.join(", ") })
        })
}

/// Adapter properties used to choose a card without opening a device.
#[derive(Clone, Debug)]
pub struct AdapterChoice {
    pub name: String,
    pub compatible: bool,
}

impl AdapterChoice {
    pub fn of(adapter: &eframe::wgpu::Adapter, surface: Option<&eframe::wgpu::Surface<'_>>) -> Self {
        let info = adapter.get_info();
        Self { name: info.name, compatible: surface.is_none_or(|s| adapter.is_surface_supported(s)) }
    }
}

/// Choose an adapter by name. The environment override follows wgpu's case-insensitive
/// substring convention among surface-compatible adapters. A saved preference prefers an
/// exact (then case-insensitive) name among compatible adapters, and if the named card is
/// only listed as incompatible with the surface still picks it (#8341: otherwise the
/// preference is kept in the dialog while wgpu silently uses another GPU). Only then does it
/// take the same card under another graphics API's name (`same_graphics_card`: a card chosen
/// under OpenGL is still found under Direct3D 12, and the other way round).
/// No match leaves selection to the normal wgpu request.
pub fn choose_adapter(adapters: &[AdapterChoice], environment: Option<&str>, preference: Option<&str>) -> Option<usize> {
    // wgpu's environment helper panics on a missing name; an override must remain recoverable.
    let compatible = || adapters.iter().enumerate().filter(|(_, a)| a.compatible);
    if let Some(name) = environment.filter(|s| !s.is_empty()) {
        let name = name.to_lowercase();
        if let Some((index, _)) = compatible().find(|(_, a)| a.name.to_lowercase().contains(&name)) {
            return Some(index);
        }
    }
    let name = preference.filter(|s| !s.is_empty())?;
    let find = |pred: &dyn Fn(&AdapterChoice) -> bool, only_compatible: bool| {
        adapters.iter().enumerate().find(|(_, a)| (!only_compatible || a.compatible) && pred(a)).map(|(i, _)| i)
    };
    find(&|a| a.name == name, true)
        .or_else(|| find(&|a| a.name.eq_ignore_ascii_case(name), true))
        .or_else(|| find(&|a| a.name == name, false))
        .or_else(|| find(&|a| a.name.eq_ignore_ascii_case(name), false))
        .or_else(|| find(&|a| solidcraft_ui_egui::prefs::same_graphics_card(name, &a.name), true))
        .or_else(|| find(&|a| solidcraft_ui_egui::prefs::same_graphics_card(name, &a.name), false))
}

/// Automatic leaves the adapter to wgpu's own request (no selector). The software renderer
/// (`cpu`) picks wgpu's fallback adapter ([`pick_cpu_adapter`]); an adapter named in
/// Preferences › Graphics (`preference`) or by `WGPU_ADAPTER_NAME` (`environment`) is taken when
/// it is there, else the one wgpu's high-performance request would pick ([`best_adapter`]). The
/// selector always names an adapter.
pub fn configure_adapter(setup: &mut eframe::egui_wgpu::WgpuSetupCreateNew, cpu: bool, environment: Option<String>, preference: Option<String>) {
    if cpu {
        setup.native_adapter_selector = Some(std::sync::Arc::new(pick_cpu_adapter));
    } else if environment.as_deref().is_some_and(|s| !s.is_empty()) || preference.as_deref().is_some_and(|s| !s.is_empty()) {
        setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters, surface| {
            let choices: Vec<_> = adapters.iter().map(|a| AdapterChoice::of(a, surface)).collect();
            let types: Vec<_> = adapters.iter().map(|a| a.get_info().device_type).collect();
            choose_adapter(&choices, environment.as_deref(), preference.as_deref())
                .or_else(|| best_adapter(&choices, &types))
                .and_then(|i| adapters.get(i))
                .cloned()
                .ok_or_else(|| "no graphics adapter can draw the window".to_string())
        }));
    }
}

/// The adapter wgpu's high-performance request picks among `choices` (`types`, their device
/// types): a discrete GPU, else integrated, else virtual, else a software one, the first of each
/// kind that can draw to the window.
pub fn best_adapter(choices: &[AdapterChoice], types: &[eframe::wgpu::DeviceType]) -> Option<usize> {
    use eframe::wgpu::DeviceType;
    let rank = |t: DeviceType| match t {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        DeviceType::VirtualGpu => 2,
        DeviceType::Cpu => 3,
        DeviceType::Other => 4,
    };
    choices.iter().zip(types).enumerate().filter(|(_, (c, _))| c.compatible).min_by_key(|(i, (_, t))| (rank(**t), *i)).map(|(i, _)| i)
}

/// The backends a Preferences › Graphics choice names (`dx12`, `vulkan`, `gl` or a comma list);
/// `None` for Automatic (`auto` or empty), the software renderer's `cpu`, or a name wgpu doesn't
/// know.
pub fn chosen_backends(preference: Option<&str>) -> Option<eframe::wgpu::Backends> {
    let preference = preference.map(str::trim).filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("auto"))?;
    if cpu_renderer_env(Some(preference)) {
        return None;
    }
    let chosen = eframe::wgpu::Backends::from_comma_list(preference);
    if chosen.is_empty() {
        log::warn!("graphics: unknown backend preference `{preference}`; using wgpu's own choice");
        return None;
    }
    Some(chosen)
}

/// The window instance's backends in place of eframe's own (`None`: eframe's, which is
/// `WGPU_BACKEND` when set, else every backend wgpu was built with):
/// - `WGPU_BACKEND` set (`env_set`): `None`, it wins.
/// - The software renderer (`cpu`): D3D12 alone on Windows, whose fallback adapter is WARP, so no
///   other graphics driver loads beside it; `None` elsewhere (lavapipe, llvmpipe).
/// - A Preferences › Graphics choice (`preference`): those backends ([`chosen_backends`]).
/// - Automatic: D3D12 alone on Windows, as Firefox's WebGPU (also wgpu) runs there, so neither
///   the Vulkan nor the OpenGL driver is loaded unless the user picks it: an Intel Vulkan driver
///   crashed the process while wgpu started it (#22110, T-2962), before any window. `None`
///   elsewhere (macOS and Linux keep eframe's own set).
pub fn window_backends(windows: bool, env_set: bool, cpu: bool, preference: Option<&str>) -> Option<eframe::wgpu::Backends> {
    if env_set {
        return None;
    }
    if cpu {
        return windows.then_some(eframe::wgpu::Backends::DX12);
    }
    chosen_backends(preference).or_else(|| windows.then_some(eframe::wgpu::Backends::DX12))
}

/// `WGPU_BACKEND`: when set, wgpu picks the backends from it, over a Preferences choice.
pub const WGPU_BACKEND_ENV: &str = "WGPU_BACKEND";
/// Set when the watchdog, rather than the user, supplies the Mesa OpenGL environment.
pub const SOFTWARE_GL_ENV: &str = "SOLIDCRAFT_WATCHDOG_SOFTWARE_GL";

/// Whether the graphics API comes from the user rather than the watchdog's Mesa retry.
pub fn user_backend_override() -> bool {
    user_backend_override_from(std::env::var(WGPU_BACKEND_ENV).ok().as_deref(), std::env::var(SOFTWARE_GL_ENV).ok().as_deref())
}

/// [`user_backend_override`] from the two environment values.
pub fn user_backend_override_from(backend: Option<&str>, software_gl: Option<&str>) -> bool {
    env_on(backend) && !env_on(software_gl)
}

/// Set on the launch that replaces one the app closed itself (a lost device, a hung GPU) when
/// that one couldn't keep every design's unsaved changes for recovery: each such design and why
/// (`recovery_ui::close`). The notice then says so, instead of "kept for recovery" (#3321).
pub const UNKEPT_ENV: &str = "SOLIDCRAFT_UNKEPT_CHANGES";

/// The longest list of designs [`UNKEPT_ENV`] passes on and a notice shows, in characters.
const UNKEPT_CHARS: usize = 1000;

/// `designs` ("name: why" each) as [`UNKEPT_ENV`] carries them: on one line, at most
/// [`UNKEPT_CHARS`] long; None when every design's unsaved changes were kept.
pub fn unkept(designs: &[String]) -> Option<String> {
    let line = designs.iter().map(|d| d.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|d| !d.is_empty()).collect::<Vec<_>>().join("; ");
    (!line.is_empty()).then(|| line.chars().take(UNKEPT_CHARS).collect())
}

/// What a restart's notice says about unsaved changes: kept for recovery (`kept`), or which
/// designs' changes weren't ([`UNKEPT_ENV`], as read at start).
pub fn unsaved_clause(unkept: Option<&str>, kept: &str) -> String {
    match unkept.map(|u| self::unkept(&[u.to_string()])) {
        Some(Some(designs)) => format!("some unsaved changes couldn't be kept for recovery ({designs})"),
        _ => kept.to_string(),
    }
}

/// Internal, process-local retry choice; never written to the graphics preference.
pub const RETRY_BACKEND_ENV: &str = "SOLIDCRAFT_STARTUP_BACKEND";
/// Why this launch is using a fallback, carried to the new process for status and Preferences.
pub const FALLBACK_NOTE_ENV: &str = "SOLIDCRAFT_GRAPHICS_FALLBACK";

/// Keep driver diagnostics on one bounded line: the window could not open (`error`), so the
/// launch starts once more on the software renderer.
pub fn fallback_note(previous: &str, error: &str) -> String {
    let previous: String = previous.chars().take(2048).collect();
    let error: String = error.chars().take(1024).collect();
    let line = format!("{previous} Graphics fallback: the window could not open ({error}); trying the software renderer.");
    line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(4096).collect()
}

/// The device feature for a 32-bit float depth buffer with a stencil (reversed depth, #1434).
pub const FLOAT_DEPTH_STENCIL: eframe::wgpu::Features = eframe::wgpu::Features::DEPTH32FLOAT_STENCIL8;

/// The environment variable that makes the macOS compatibility shim report an older OS
/// version to wgpu's Metal backend. On OCLP-patched machines the Metal compiler accepts
/// only up to the MSL standard of the original GPU, not the one the patched OS reports,
/// so wgpu picks a standard that the compiler refuses (`invalid value 'metal3.2'`).
/// Setting this variable before the process starts causes the OS to report the older
/// version and wgpu selects a supported MSL standard (#3080, #4605).
#[cfg(target_os = "macos")]
pub const SYSTEM_VERSION_COMPAT_ENV: &str = "SYSTEM_VERSION_COMPAT";

/// The NVRAM variable that OpenCore Legacy Patcher writes on every OCLP-booted system.
/// Its presence is the primary signal that `SYSTEM_VERSION_COMPAT=1` is needed.
#[cfg(target_os = "macos")]
pub const OCLP_NVRAM_KEY: &str = "4D1FDA02-38C7-4A6A-9CC6-4BCCA8B30102:OCLP-Version";

/// Where macOS keeps its `nvram` tool.
#[cfg(target_os = "macos")]
const NVRAM_TOOL: &str = "/usr/sbin/nvram";

/// `true` if the OCLP NVRAM key is present on this system.
///
/// Runs `/usr/sbin/nvram <key>` and treats exit 0 as present. The full path keeps a `PATH` that
/// lacks `/usr/sbin`, or lists a look-alike first, from changing the answer. Any error (missing
/// binary, permission denied, key absent) returns `false`: this is a best-effort probe.
#[cfg(target_os = "macos")]
pub fn oclp_nvram_present() -> bool {
    std::process::Command::new(NVRAM_TOOL).arg(OCLP_NVRAM_KEY).output().map(|o| o.status.success()).unwrap_or(false)
}

/// Whether to re-launch with `SYSTEM_VERSION_COMPAT=1`: it is not set yet and OCLP shows through
/// the NVRAM key. The probe runs only when it is needed, so a re-launched process (variable
/// set) never starts `nvram`.
#[cfg(target_os = "macos")]
fn compat_wanted(compat_set: bool, nvram: impl FnOnce() -> bool) -> bool {
    !compat_set && nvram()
}

/// If this process is running under OCLP and `SYSTEM_VERSION_COMPAT` has not been set,
/// re-launch the current binary with `SYSTEM_VERSION_COMPAT=1` added to the environment,
/// then exit with the child's status code.
///
/// `SYSTEM_VERSION_COMPAT=1` must be present **before** the process starts: setting it
/// with `std::env::set_var` inside `main` is too late because the macOS frameworks have
/// already queried the OS version by then, so the program starts itself again with the variable
/// set and waits for that child.
///
/// Returns `Ok(false)` immediately when:
/// - `SYSTEM_VERSION_COMPAT` is already set (re-launched process, no loop), or
/// - the OCLP NVRAM key is absent.
///
/// Returns `Err` only when `std::env::current_exe()` fails or the child process cannot
/// be spawned; the caller should log the error and continue normally.
///
/// Never returns `Ok(true)`: a successful re-launch exits the current process.
#[cfg(target_os = "macos")]
pub fn relaunch_with_version_compat() -> Result<bool, String> {
    // A set variable means this is the re-launched process: no loop.
    if !compat_wanted(std::env::var_os(SYSTEM_VERSION_COMPAT_ENV).is_some(), oclp_nvram_present) {
        return Ok(false);
    }
    log::info!("startup: OCLP detected; re-launching with {}=1", SYSTEM_VERSION_COMPAT_ENV);
    solidcraft_engine::note!("SolidCraft: OCLP detected; re-launching with {}=1", SYSTEM_VERSION_COMPAT_ENV);
    let exe = std::env::current_exe().map_err(|e| format!("could not find own executable: {e}"))?;
    let status = std::process::Command::new(&exe)
        .args(std::env::args_os().skip(1))
        .env(SYSTEM_VERSION_COMPAT_ENV, "1")
        .status()
        .map_err(|e| format!("could not re-launch with {}: {e}", SYSTEM_VERSION_COMPAT_ENV))?;
    std::process::exit(status.code().unwrap_or(1));
}

/// Windows with OpenGL, decided once the window is open: the adapter wgpu picked draws with
/// `backend`. The OpenGL surface lives inside a borderless child `HWND` (`native_frame`), so the
/// application bar stays the title bar. When that child could not be made (`child_surface_hosted`
/// is false), the window switches to the system title bar (#22530, #2063): without OS decorations
/// it keeps its caption style while having no frame, and some OpenGL drivers (older Intel HD/UHD)
/// then show the picture a caption's height lower than the window, so it no longer lines up with
/// the pointer.
pub fn system_title_bar_for_adapter(windows: bool, backend: eframe::wgpu::Backend, child_surface_hosted: bool) -> bool {
    windows && !child_surface_hosted && backend == eframe::wgpu::Backend::Gl
}

/// The `--max-file-size` value (#4086): a size such as `2GB` or `1500MB`, at most 16 GB. It raises
/// the largest STEP/import and design file this run reads, over the saved preference, without
/// saving anything. A missing or bad value stops the start with this error.
pub fn max_file_size(value: Option<&str>) -> Result<u64, String> {
    let value = value.ok_or("--max-file-size needs a size, for example --max-file-size 2GB")?;
    solidcraft_engine::io::limits::parse_flag(value).map_err(|e| format!("--max-file-size: {e}"))
}

/// The message shown when no window could be opened at all.
pub fn no_window_message(error: &str, settings: Option<&Path>) -> String {
    let folder = settings.map(|d| d.display().to_string()).unwrap_or_else(|| "the SolidCraft settings folder".into());
    format!(
        "SolidCraft could not open its window.\n\n{error}\n\n\
         The software renderer was tried too. Things to try:\n\
         - Install or update the graphics driver (on Windows, from the GPU maker's site rather than Windows Update).\n\
         - Over Remote Desktop or in a virtual machine, enable 3D acceleration or run it on the machine itself.\n\
         - Start it once with `solidcraft --safe-mode`.\n\
         - Rename the settings folder: {folder}\n\n\
         More: https://docs.solidcraft.io/guide/troubleshooting.html"
    )
}

/// This is the 32-bit Windows program. Direct3D 12 refuses every pipeline there on current Windows,
/// also on the software renderer: wgpu lays out their settings wrongly in 32-bit programs
/// (gfx-rs/wgpu#11520, #37249). Remove what depends on this when the wgpu we use has the fix.
pub const PROGRAM_32_BIT: bool = cfg!(all(target_os = "windows", target_arch = "x86"));

/// The message when the 32-bit SolidCraft can't open its window on 64-bit Windows, which can run
/// the 64-bit download. `windows` is `PROCESSOR_ARCHITEW6432`, which Windows sets only for a 32-bit
/// program on a 64-bit system, to that system's processor. `None` on a 32-bit PC.
pub fn needs_64_bit_message(error: &str, program_32_bit: bool, windows: Option<&str>) -> Option<String> {
    let installer = match windows.filter(|_| program_32_bit)?.trim().to_ascii_uppercase().as_str() {
        "AMD64" => "solidcraft-windows-x64.msi",
        "ARM64" => "solidcraft-windows-arm64.msi",
        _ => return None,
    };
    Some(format!(
        "This is the 32-bit SolidCraft, and it can't open its window on this PC.\n\n\
         Your Windows is 64-bit, so install the 64-bit SolidCraft instead:\n\
         https://github.com/tangency-labs/solidcraft/releases/latest/download/{installer}\n\n\
         {error}"
    ))
}

/// `solidcraft --open-url LINK`, as the system starts SolidCraft for a `solidcraft://` link
/// (Windows' `--open-url "%1"`, the Linux handler entry's `--open-url %u`). `None`: no
/// `--open-url`, an ordinary launch. `Some(link)`: the argument right after the first
/// `--open-url` (`None` when there is none, or it isn't text). Every other argument is ignored,
/// so a link holding quotes or spaces, which a shell or the Windows command line may split into
/// more arguments, can never add an option (`--control`, `--theme-file`) or a file.
pub fn open_url_argument(args: impl IntoIterator<Item = std::ffi::OsString>) -> Option<Option<String>> {
    let mut args = args.into_iter();
    args.by_ref().find(|a| a == "--open-url")?;
    Some(args.next().and_then(|link| link.into_string().ok()))
}

/// The path a `file:` URL names. Only `file:///path` and `file://localhost/path`; `None` for
/// anything else (another host, a bad escape, a NUL), which is dropped rather than taken as a
/// path. On unix the escapes decode to bytes, so a name that isn't UTF-8 comes through as it is.
pub fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') || path.contains(['?', '#']) {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut it = path.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = [it.next()?, it.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    if bytes.contains(&0) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(&bytes)))
    }
    #[cfg(not(unix))]
    {
        let path = String::from_utf8(bytes).ok()?;
        // Windows: `file:///C:/designs/part.sc` names `C:/designs/part.sc`.
        let drive = path.as_bytes().get(1..3).is_some_and(|d| d.first().is_some_and(u8::is_ascii_alphabetic) && d.get(1) == Some(&b':'));
        Some(PathBuf::from(if cfg!(windows) && drive { path.get(1..).unwrap_or(&path) } else { path.as_str() }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_urls_name_local_paths() {
        use super::file_url_path;
        use std::path::Path;
        assert_eq!(file_url_path("file:///home/me/My%20part.sc").as_deref(), Some(Path::new("/home/me/My part.sc")));
        assert_eq!(file_url_path("file://localhost/tmp/a.step").as_deref(), Some(Path::new("/tmp/a.step")));
        assert_eq!(file_url_path("file:///tmp/%C3%A9.sc").as_deref(), Some(Path::new("/tmp/é.sc")));
        assert_eq!(file_url_path("file://server/share/a.sc"), None);
        assert_eq!(file_url_path("file:///tmp/a%2"), None);
        assert_eq!(file_url_path("file:///tmp/a%00.sc"), None);
        assert_eq!(file_url_path("file:///tmp/a.sc?x"), None);
        assert_eq!(file_url_path("https://example.com/a.sc"), None);
        #[cfg(unix)]
        {
            // Latin-1 `é`: not UTF-8, still the file's name.
            use std::os::unix::ffi::OsStrExt;
            let path = file_url_path("file:///tmp/caf%E9.sc").unwrap();
            assert_eq!(path.as_os_str().as_bytes(), b"/tmp/caf\xe9.sc");
        }
        #[cfg(windows)]
        assert_eq!(file_url_path("file:///C:/designs/a.sc").as_deref(), Some(Path::new("C:/designs/a.sc")));
    }

    #[test]
    fn an_open_url_launch_takes_the_link_and_nothing_else() {
        use super::open_url_argument;
        let args = |list: &[&str]| list.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        // A link holding a quote, spaces and an option arrives as one argument and stays one.
        let crafted = r#"solidcraft://workshop/plugin/maker/gears" --control 1234 --theme-file /tmp/x.json "#;
        assert_eq!(open_url_argument(args(&["--open-url", crafted])), Some(Some(crafted.to_string())));
        // Split into more arguments (the Windows command line ends `"%1"` at the quote): only the
        // first is the link, and the rest is never read as options or files.
        let split =
            args(&["--open-url", "solidcraft://workshop/plugin/maker/gears", "--control", "1234", "--theme-file", "/tmp/x.json", "/etc/passwd"]);
        assert_eq!(open_url_argument(split), Some(Some("solidcraft://workshop/plugin/maker/gears".to_string())));
        // Options before it are ignored too, and a second `--open-url` is only text.
        let before = args(&["--control", "1234", "--open-url", "solidcraft://workshop/model/a/b", "--open-url", "solidcraft://workshop/model/c/d"]);
        assert_eq!(open_url_argument(before), Some(Some("solidcraft://workshop/model/a/b".to_string())));
        assert_eq!(open_url_argument(args(&["--open-url"])), Some(None));
        // Not an open-url launch: the ordinary parser reads the arguments.
        assert_eq!(open_url_argument(args(&["--control", "1234", "part.sc"])), None);
        // The crafted text is refused by the link parser, so nothing is looked up.
        assert!(solidcraft_ui_egui::workshop::link::parse(crafted).is_none());
    }

    use super::*;

    fn cards() -> Vec<AdapterChoice> {
        ["Integrated", "Discrete small", "Discrete large"].into_iter().map(|name| AdapterChoice { name: name.into(), compatible: true }).collect()
    }

    #[test]
    fn max_file_size_parses_sizes_and_refuses_bad_ones() {
        assert_eq!(max_file_size(Some("2GB")), Ok(2 << 30));
        assert_eq!(max_file_size(Some("1500MB")), Ok(1500 << 20));
        for bad in [None, Some(""), Some("2"), Some("17GB"), Some("lots"), Some("-1GB")] {
            let error = max_file_size(bad).unwrap_err();
            assert!(error.contains("--max-file-size"), "{bad:?}: {error}");
        }
    }

    #[test]
    fn adapter_names_environment_override_and_missing_card_fallback() {
        let cards = cards();
        assert_eq!(choose_adapter(&cards, None, Some("Discrete small")), Some(1));
        assert_eq!(choose_adapter(&cards, Some("LARGE"), Some("Discrete small")), Some(2));
        assert_eq!(choose_adapter(&cards, None, Some("removed")), None);
        assert_eq!(choose_adapter(&cards, Some("missing"), Some("Discrete small")), Some(1));
        assert_eq!(choose_adapter(&cards, Some(""), Some("Discrete small")), Some(1));
        assert_eq!(choose_adapter(&cards, None, Some("discrete small")), Some(1), "preference matches without regard to case");
        assert_eq!(choose_adapter(&cards, None, Some("Discrete")), None, "a preference is the full name, not a substring");
        // One card, two names: OpenGL adds the driver's suffix, Direct3D 12 and Vulkan don't.
        let card = |name: &str| AdapterChoice { name: name.into(), compatible: true };
        let dx12 = [card("Intel(R) UHD Graphics 630"), card("NVIDIA GeForce RTX 3080")];
        let gl = [card("Intel(R) UHD Graphics 630"), card("NVIDIA GeForce RTX 3080/PCIe/SSE2")];
        assert_eq!(choose_adapter(&dx12, None, Some("NVIDIA GeForce RTX 3080/PCIe/SSE2")), Some(1), "chosen under OpenGL, found under Direct3D 12");
        assert_eq!(choose_adapter(&gl, None, Some("NVIDIA GeForce RTX 3080")), Some(1), "chosen under Direct3D 12, found under OpenGL");
        assert_eq!(choose_adapter(&dx12, None, Some("NVIDIA GeForce RTX 3090/PCIe/SSE2")), None, "another card is still missing");
        assert_eq!(choose_adapter(&dx12, None, Some("NVIDIA GeForce/PCIe/SSE2")), None, "a part of the name is not the card");
        assert_eq!(choose_adapter(&dx12, None, Some("/PCIe/SSE2")), None);
        let both = [card("NVIDIA GeForce RTX 3080"), card("NVIDIA GeForce RTX 3080/PCIe/SSE2")];
        assert_eq!(choose_adapter(&both, None, Some("NVIDIA GeForce RTX 3080/PCIe/SSE2")), Some(1), "the exact name comes first");
    }

    #[test]
    fn automatic_adapter_leaves_selection_to_wgpu() {
        let mut cards = cards();
        assert_eq!(choose_adapter(&cards, None, None), None);
        assert_eq!(choose_adapter(&cards, Some(""), Some("")), None);
        cards[2].compatible = false;
        // Environment still needs a compatible adapter; a preference keeps the named card (#8341).
        assert_eq!(choose_adapter(&cards, Some("large"), Some("Discrete large")), Some(2));
        assert_eq!(choose_adapter(&cards, Some("small"), None), Some(1));
        assert_eq!(choose_adapter(&[], None, None), None);
    }

    #[test]
    fn preference_keeps_a_named_card_even_when_surface_says_incompatible() {
        let mut cards = cards();
        cards[1].compatible = false;
        assert_eq!(choose_adapter(&cards, None, Some("Discrete small")), Some(1));
        assert_eq!(choose_adapter(&cards, None, Some("discrete SMALL")), Some(1));
    }

    #[test]
    fn automatic_adapter_preserves_the_previous_request_configuration() {
        use eframe::egui_wgpu::WgpuSetupCreateNew;
        let previous = WgpuSetupCreateNew::without_display_handle();
        for preference in [None, Some(String::new())] {
            let mut setup = WgpuSetupCreateNew::without_display_handle();
            configure_adapter(&mut setup, false, None, preference);
            assert!(setup.native_adapter_selector.is_none(), "Automatic must use the normal wgpu request");
            assert_eq!(setup.power_preference, previous.power_preference);
            assert_eq!(setup.instance_descriptor.backends, previous.instance_descriptor.backends);
        }
        let mut setup = WgpuSetupCreateNew::without_display_handle();
        configure_adapter(&mut setup, false, Some("missing".into()), Some("removed".into()));
        assert!(setup.native_adapter_selector.unwrap()(&[], None).is_err(), "no adapter at all is an error, not a silent none");
    }

    /// One launch: `begin` on the record, then the launch's outcome. Returns why it was safe.
    fn launch(record: &mut SafeGraphics, previous_failed: bool, outcome: &str) -> Option<SafeGraphicsReason> {
        let reason = record.begin(previous_failed, true, false);
        if reason.is_none() {
            match outcome {
                "proved" => record.proved(),
                "closed" => record.closed_normally(),
                "lost" => record.lost_device(),
                _ => {}
            }
        }
        reason
    }

    /// A working machine never sees safe graphics, whether it quits early or runs on.
    #[test]
    fn safe_graphics_never_triggers_on_launches_that_come_up() {
        let mut record = SafeGraphics::default();
        for outcome in ["proved", "closed", "proved", "closed", "closed"] {
            assert_eq!(launch(&mut record, false, outcome), None);
        }
        assert_eq!(record, SafeGraphics::default());
    }

    /// The launch after one that never reached "app up" (its trial still set, or the start marker
    /// counted it), or that lost its device, is safe; the one after that tries full graphics again.
    #[test]
    fn safe_graphics_triggers_after_a_failed_start_or_a_lost_device() {
        let mut record = SafeGraphics::default();
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Failed), "trial left set by a crash");
        assert_eq!(record.failures, 1);
        assert_eq!(launch(&mut record, false, "proved"), None, "one failure: full graphics is tried again");
        assert_eq!(record.failures, 0, "a proved launch forgets the failure");

        let mut record = SafeGraphics::default();
        assert_eq!(launch(&mut record, true, ""), Some(SafeGraphicsReason::Failed), "the start marker from an older version");
        let mut record = SafeGraphics::default();
        assert_eq!(launch(&mut record, false, "proved"), None);
        record.lost_device();
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Failed), "a loss after the proof still counts");

        // Launches driven over the control channel neither count nor are counted.
        let mut record = SafeGraphics { trial: true, ..SafeGraphics::default() };
        assert_eq!(record.begin(true, false, false), None);
        assert!(!record.trial);
    }

    /// Two failed full-graphics launches in a row make safe graphics stick, through any number
    /// of launches, until Try full graphics clears it; one more failure sticks again, and a full
    /// launch that proves itself clears everything.
    #[test]
    fn safe_graphics_sticks_after_two_failures_until_full_graphics_is_asked_for() {
        let mut record = SafeGraphics::default();
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Failed));
        assert_eq!(launch(&mut record, false, "crash"), None, "the retry");
        for _ in 0..4 {
            assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Sticky));
        }
        assert_eq!(record.failures, 2, "safe launches are not full-graphics failures");
        // A safe launch that failed itself does not count as a full-graphics failure either.
        assert_eq!(launch(&mut record, true, ""), Some(SafeGraphicsReason::Sticky));
        assert_eq!(record.failures, 2);
        // Try full graphics (the UI clears `sticky` and `next` in graphics.json).
        record.sticky = false;
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Sticky), "one more failure sticks again");
        record.sticky = false;
        assert_eq!(launch(&mut record, false, "proved"), None);
        assert_eq!(record.failures, 0);
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Failed), "a fresh first failure is not sticky");
    }

    /// #24655: Intel iGPUs whose full-graphics launches failed twice (under Vulkan, 0.49 to
    /// 0.51) stayed on the software renderer (WARP) on 0.52, which starts them on Direct3D 12,
    /// although the Intel adapter was listed. Failures belong to the build and drivers they
    /// happened on: a new build or driver tries the hardware adapter again, which then wins over
    /// WARP; the same build and drivers stay safe until Try full graphics.
    #[test]
    fn sticky_safe_graphics_from_another_build_or_driver_tries_the_hardware_adapter_again() {
        use eframe::wgpu::DeviceType;
        let old = "0.51.2 23e6bdd8|drivers-a";
        let new = "0.53.0 00000000|drivers-a";
        let mut record = SafeGraphics::default();
        assert_eq!(record.for_build(old), None, "a fresh record has nothing to forget");
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Failed));
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Sticky));
        assert_eq!(record.for_build(old), None, "the same build and drivers keep it");
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Sticky));

        // The update: the failures are forgotten and the launch is full graphics.
        assert_eq!(record.for_build(new), Some((2, true)));
        assert_eq!(launch(&mut record, false, "proved"), None);
        assert_eq!(record.for_build(new), None);
        assert_eq!(launch(&mut record, false, "closed"), None, "and stays full graphics");

        // A new graphics driver on the same build does the same.
        let mut stuck = SafeGraphics { failures: 2, sticky: true, last_safe: true, build: Some(new.into()), ..SafeGraphics::default() };
        assert_eq!(stuck.for_build("0.53.0 00000000|drivers-b"), Some((2, true)));
        assert_eq!(stuck.begin(false, true, false), None);

        // A record written before builds were kept (0.52.0 and older) is from another build.
        let mut legacy = SafeGraphics { failures: 2, sticky: true, last_safe: true, ..SafeGraphics::default() };
        assert_eq!(legacy.for_build(new), Some((2, true)));
        assert_eq!(legacy.begin(false, true, false), None);
        let dir = scratch("safe-graphics-build");
        let path = dir.join("graphics.json");
        std::fs::write(&path, r#"{"safe_graphics":{"failures":2,"trial":false,"sticky":true,"next":false,"last_safe":true,"backend":null}}"#)
            .unwrap();
        assert_eq!(update_safe_graphics(&path, |r| r.for_build(new).and(r.begin(false, true, false))).unwrap(), None);
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!((saved["safe_graphics"]["sticky"].as_bool(), saved["safe_graphics"]["build"].as_str()), (Some(false), Some(new)));
        let _ = std::fs::remove_dir_all(&dir);

        // Still failing on the new build: one safe launch, one more try, then it sticks again.
        let mut record = SafeGraphics::default();
        record.for_build(new);
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Failed));
        assert_eq!(launch(&mut record, false, "crash"), None);
        assert_eq!(launch(&mut record, false, ""), Some(SafeGraphicsReason::Sticky));
        assert!(safe_graphics_why(SafeGraphicsReason::Sticky, 2, 0, false).contains("2 full-graphics launches of this build failed"));

        // Full graphics on the adapters these reports list: the Intel adapter, never WARP.
        let choice = |name: &str| AdapterChoice { name: name.into(), compatible: true };
        let listed = [choice("Microsoft Basic Render Driver"), choice("Intel(R) UHD Graphics 630")];
        assert_eq!(best_adapter(&listed, &[DeviceType::Cpu, DeviceType::IntegratedGpu]), Some(1));
        let listed = [choice("Intel(R) UHD Graphics 620"), choice("Microsoft Basic Render Driver")];
        assert_eq!(best_adapter(&listed, &[DeviceType::IntegratedGpu, DeviceType::Cpu]), Some(0));
        assert_eq!(choose_adapter(&listed, None, Some("Intel(R) UHD Graphics 620")), Some(0), "a saved Intel choice is kept");
    }

    /// Asked for in Preferences: the next launch only. `--safe-mode` is safe graphics too.
    #[test]
    fn safe_graphics_asked_for_applies_to_one_launch_and_the_record_survives_graphics_json() {
        let mut record = SafeGraphics { next: true, ..SafeGraphics::default() };
        assert_eq!(launch(&mut record, false, "closed"), Some(SafeGraphicsReason::Asked));
        assert_eq!(launch(&mut record, false, "closed"), None);
        assert_eq!(record.begin(false, true, true), Some(SafeGraphicsReason::Asked));

        let dir = scratch("safe-graphics");
        let path = dir.join("graphics.json");
        std::fs::write(&path, r#"{"backend":"vulkan","msaa":8,"safe_graphics":{"failures":"x","sticky":7}}"#).unwrap();
        assert_eq!(update_safe_graphics(&path, |r| r.clone()).unwrap(), SafeGraphics::default(), "wrong types read as defaults");
        update_safe_graphics(&path, |r| r.begin(false, true, false)).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["backend"], "vulkan");
        assert_eq!(saved["msaa"], 8);
        assert_eq!(saved["safe_graphics"]["trial"], true);
        std::fs::write(&path, "not json").unwrap();
        assert!(update_safe_graphics(&path, |r| r.begin(true, true, false)).is_err(), "unreadable settings are left alone");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("solidcraft-startup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn isolated_settings_are_explicit_absolute_and_never_fall_back() {
        let default = std::env::temp_dir().join("ordinary-settings");
        assert_eq!(settings_directory(None, Some(default.clone())).unwrap(), Some(default.clone()));
        let selected = std::env::temp_dir().join("solidcraft-isolated-settings-fixture");
        assert_eq!(settings_directory(Some(selected.as_os_str()), Some(default.clone())).unwrap(), Some(selected));
        for raw in ["", "relative/settings", "../ordinary"] {
            assert!(settings_directory(Some(std::ffi::OsStr::new(raw)), Some(default.clone())).is_err());
        }
        let file = std::env::current_exe().unwrap();
        assert!(settings_directory(Some(file.as_os_str()), Some(default)).is_err());
    }

    // These restart contracts apply to Windows and macOS as well as Linux.
    #[test]
    fn graphics_restart_applies_saved_choices_and_reopens_saved_designs() {
        use std::ffi::OsStr;
        let program = std::env::current_exe().unwrap();
        let designs = vec!["/saved/first design.sc".to_string(), "/saved/second.sc".to_string()];
        let command = crate::graphics_restart_command(&program, &[], &designs);
        assert_eq!(command.get_program(), program.as_os_str());
        assert_eq!(command.get_args().collect::<Vec<_>>(), designs.iter().map(OsStr::new).collect::<Vec<_>>());
        let changes: std::collections::BTreeMap<_, _> = command.get_envs().collect();
        for variable in [
            crate::startup::RETRY_BACKEND_ENV,
            crate::startup::FALLBACK_NOTE_ENV,
            crate::startup::RENDERER_ENV,
            crate::startup::SAFE_MODE_ENV,
            crate::device_lost::LOST_ENV,
            crate::device_lost::REASON_ENV,
        ] {
            assert_eq!(changes.get(OsStr::new(variable)), Some(&None), "{variable}");
        }
        assert!(!changes.contains_key(OsStr::new(crate::startup::WGPU_BACKEND_ENV)));
        assert!(!changes.contains_key(OsStr::new("SOLIDCRAFT_SETTINGS_DIR")));
        assert!(!changes.contains_key(OsStr::new("WGPU_ADAPTER_NAME")));
    }

    #[test]
    fn graphics_restart_uses_an_appimage_only_from_its_own_existing_mount() {
        use crate::graphics_restart_program;
        use std::ffi::OsStr;
        let root = std::env::temp_dir().join("solidcraft-graphics-restart-fixture");
        let appdir = root.join("mount");
        let mounted = appdir.join("usr").join("bin").join("solidcraft");
        let image = root.join("SolidCraft.AppImage");
        let outside = root.join("source").join("solidcraft");
        let looks_similar = root.join("mount-other").join("solidcraft");
        let exists = |path: &std::path::Path| path == image;
        assert_eq!(graphics_restart_program(Some(&mounted), Some(image.as_os_str()), Some(appdir.as_os_str()), exists), Some(image.clone()));
        for executable in [&outside, &looks_similar] {
            assert_eq!(
                graphics_restart_program(Some(executable), Some(image.as_os_str()), Some(appdir.as_os_str()), exists),
                Some(executable.to_path_buf()),
                "a launcher inherited from another process is ignored"
            );
        }
        for (appimage, directory) in [
            (None, Some(appdir.as_os_str())),
            (Some(image.as_os_str()), None),
            (Some(OsStr::new("")), Some(appdir.as_os_str())),
            (Some(image.as_os_str()), Some(OsStr::new(""))),
            (Some(OsStr::new("relative.AppImage")), Some(appdir.as_os_str())),
        ] {
            assert_eq!(graphics_restart_program(Some(&mounted), appimage, directory, exists), Some(mounted.clone()));
        }
        assert_eq!(
            graphics_restart_program(Some(&mounted), Some(image.as_os_str()), Some(appdir.as_os_str()), |_| false),
            Some(mounted.clone()),
            "a missing outer image cannot replace the running executable"
        );
        assert_eq!(graphics_restart_program(None, Some(image.as_os_str()), Some(appdir.as_os_str()), exists), None);
    }

    #[test]
    fn graphics_restart_keeps_launch_options_and_uses_the_current_saved_tabs() {
        let original = [
            "--safe-mode",
            "--control",
            "7878",
            "original design.sc",
            "--theme-file",
            "a theme.json",
            "--sample",
            "--read-only",
            "--max-file-size",
            "2GB",
            "other-original.sc",
            "--max-file-size=3GB",
        ];
        let args = crate::graphics_restart_args(original.into_iter().map(str::to_string));
        assert_eq!(args, ["--control", "7878", "--theme-file", "a theme.json", "--max-file-size", "2GB", "--max-file-size=3GB"]);
        let program = std::env::current_exe().unwrap();
        let designs = ["current saved.sc".to_string()];
        let command = crate::graphics_restart_command(&program, &args, &designs);
        assert_eq!(
            command.get_args().map(|value| value.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            ["--control", "7878", "--theme-file", "a theme.json", "--max-file-size", "2GB", "--max-file-size=3GB", "current saved.sc"]
        );
        for missing_value in ["--control", "--theme-file", "--max-file-size"] {
            assert!(crate::graphics_restart_args([missing_value.to_string()]).is_empty());
        }
    }

    /// A launch for a `solidcraft://` link ignores every other argument, as split from a crafted
    /// link; restarting its graphics must not then apply them.
    #[test]
    fn graphics_restart_of_a_link_launch_keeps_no_options() {
        let crafted = ["--open-url", "solidcraft://workshop/model/a", "--theme-file", "theme.json", "--control", "7878", "--max-file-size=3GB"];
        assert!(open_url_argument(crafted.iter().map(std::ffi::OsString::from)).is_some(), "a link launch");
        assert!(crate::graphics_restart_args(crafted.into_iter().map(str::to_string)).is_empty());
        let after = ["--theme-file", "theme.json", "--open-url", "solidcraft://workshop/model/a"];
        assert!(crate::graphics_restart_args(after.into_iter().map(str::to_string)).is_empty(), "options before the link too");
        assert_eq!(
            crate::graphics_restart_args(["--theme-file", "theme.json"].map(str::to_string)),
            ["--theme-file", "theme.json"],
            "an ordinary launch keeps them"
        );
    }

    #[test]
    fn startup_graphics_api_is_authoritative_over_stale_ui_preferences() {
        use serde_json::json;
        for choice in ["auto", "vulkan", "dx12", "metal", "gl", "dx12,vulkan"] {
            for safe in [false, true] {
                let mut app = crate::SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
                let stored = json!({"preferences":{"graphics_backend":"gl"}}).to_string();
                let saved = json!({"backend":choice});
                crate::restore_preferences(&mut app, Some(&stored), Some(&saved), safe);
                assert_eq!(app.preferences.graphics_backend, choice);
            }
        }
        let mut app = crate::SolveApp::new(solidcraft_engine_app::session(), crate::Services::default());
        app.preferences.graphics_backend = "vulkan".into();
        crate::restore_graphics_preferences(&mut app, None);
        assert_eq!(app.preferences.graphics_backend, "auto");
    }
    fn backend_settings(path: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn pending_backend(previous: &str) -> serde_json::Value {
        serde_json::json!({
            "backend": "vulkan",
            "backend_trial": {"requested": "vulkan", "previous": previous, "started": false},
            "msaa": 8,
            "adapter": "Saved GPU",
            "window_system": "x11",
            "future_setting": {"enabled": true}
        })
    }

    #[test]
    fn backend_start_marks_the_attempt_before_selection_and_keeps_it_after_a_presented_frame() {
        let dir = scratch("backend-confirm");
        let path = dir.join("graphics.json");
        let original = pending_backend("auto");
        std::fs::write(&path, original.to_string()).unwrap();

        let launch = prepare_backend_start(&path, true).unwrap();
        assert_eq!(launch.backend.as_deref(), Some("vulkan"));
        assert!(launch.note.is_none());
        let attempt = launch.attempt.unwrap();
        assert_eq!(attempt, BackendAttempt { requested: "vulkan".into(), previous: "auto".into() });
        let mut started = original.clone();
        started["backend_trial"]["started"] = serde_json::json!(true);
        assert_eq!(backend_settings(&path), started, "selection is returned only after the started marker is durable");

        confirm_backend_start(&path, &attempt).unwrap();
        let mut kept = original;
        kept.as_object_mut().unwrap().remove(BACKEND_TRIAL);
        assert_eq!(backend_settings(&path), kept, "confirmation changes no other graphics preferences");
        let next = prepare_backend_start(&path, true).unwrap();
        assert_eq!(next.backend.as_deref(), Some("vulkan"));
        assert!(next.attempt.is_none() && next.note.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn interrupted_backend_start_restores_the_exact_previous_choice_once() {
        solidcraft_ui_egui::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let dir = scratch("backend-interrupted");
        let path = dir.join("graphics.json");
        for (previous, label) in [("auto", "Automatic"), (" dx12, vulkan ", " dx12, vulkan "), ("", "Automatic")] {
            let mut expected = pending_backend(previous);
            std::fs::write(&path, expected.to_string()).unwrap();
            assert!(prepare_backend_start(&path, true).unwrap().attempt.is_some());

            // A process crash leaves the started marker; the next normal launch rolls back.
            let recovered = prepare_backend_start(&path, true).unwrap();
            assert_eq!(recovered.backend.as_deref(), Some(previous));
            assert!(recovered.attempt.is_none());
            assert_eq!(
                recovered.note,
                Some(format!("The previous start with Vulkan did not open the window. SolidCraft restored {label}.")),
                "recovery describes both APIs using their displayed names"
            );
            expected["backend"] = serde_json::json!(previous);
            expected.as_object_mut().unwrap().remove(BACKEND_TRIAL);
            assert_eq!(backend_settings(&path), expected, "only the attempted API is reverted");
            assert!(prepare_backend_start(&path, true).unwrap().note.is_none(), "the notice is not repeated");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn safe_override_and_fallback_launches_leave_backend_attempts_untouched() {
        let dir = scratch("backend-bypass");
        let path = dir.join("graphics.json");
        assert_eq!(prepare_backend_start(&path, true).unwrap(), BackendLaunch::default());
        assert!(!path.exists(), "default startup does not create a settings file");
        for started in [false, true] {
            let mut saved = pending_backend("dx12");
            saved["backend_trial"]["started"] = serde_json::json!(started);
            let bytes = serde_json::to_vec_pretty(&saved).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            let launch = prepare_backend_start(&path, false).unwrap();
            assert_eq!(launch.backend.as_deref(), Some("vulkan"));
            assert!(launch.attempt.is_none() && launch.note.is_none());
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "even an interrupted attempt waits for a normal launch");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn backend_start_rollback_and_confirmation_cannot_overwrite_a_newer_choice() {
        let dir = scratch("backend-ownership");
        let path = dir.join("graphics.json");
        let saved = pending_backend("dx12");
        std::fs::write(&path, saved.to_string()).unwrap();
        let attempt = prepare_backend_start(&path, true).unwrap().attempt.unwrap();
        rollback_backend_start(&path, &attempt).unwrap();
        let mut reverted = saved.clone();
        reverted["backend"] = serde_json::json!("dx12");
        reverted.as_object_mut().unwrap().remove(BACKEND_TRIAL);
        assert_eq!(backend_settings(&path), reverted, "handled failure restores the last working preference");

        for newer in [
            serde_json::json!({"backend": "gl"}),
            serde_json::json!({"backend": "vulkan", "backend_trial": {"previous": "dx12", "requested": "vulkan", "started": false}}),
            serde_json::json!({"backend": "vulkan", "backend_trial": {"previous": "auto", "requested": "vulkan", "started": true}}),
            serde_json::json!({"backend": "gl", "backend_trial": {"previous": "dx12", "requested": "vulkan", "started": true}}),
        ] {
            let bytes = serde_json::to_vec_pretty(&newer).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            confirm_backend_start(&path, &attempt).unwrap();
            rollback_backend_start(&path, &attempt).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "stale launch state cannot consume another preference");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_backend_guards_use_the_previous_api_or_automatic_without_touching_other_settings() {
        let dir = scratch("backend-malformed");
        let path = dir.join("graphics.json");
        for (trial, expected_backend) in [
            (serde_json::json!(null), "auto"),
            (serde_json::json!(42), "auto"),
            (serde_json::json!({}), "auto"),
            (serde_json::json!({"requested": "vulkan", "previous": "dx12"}), "dx12"),
            (serde_json::json!({"requested": "vulkan", "previous": "dx12", "started": "yes"}), "dx12"),
            (serde_json::json!({"requested": "vulkan", "previous": "x".repeat(257), "started": false}), "auto"),
        ] {
            let mut saved = pending_backend("auto");
            saved["backend_trial"] = trial;
            std::fs::write(&path, saved.to_string()).unwrap();
            let launch = prepare_backend_start(&path, true).unwrap();
            assert_eq!(launch.backend.as_deref(), Some(expected_backend));
            assert!(launch.attempt.is_none());
            saved["backend"] = serde_json::json!(expected_backend);
            saved.as_object_mut().unwrap().remove(BACKEND_TRIAL);
            assert_eq!(backend_settings(&path), saved);
        }

        let mut saved = pending_backend("auto");
        saved["backend"] = serde_json::json!("gl");
        std::fs::write(&path, saved.to_string()).unwrap();
        let launch = prepare_backend_start(&path, true).unwrap();
        assert_eq!(launch.backend.as_deref(), Some("gl"), "a stale marker cannot replace a newer API");
        assert!(launch.attempt.is_none() && launch.note.is_none());
        saved.as_object_mut().unwrap().remove(BACKEND_TRIAL);
        assert_eq!(backend_settings(&path), saved);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_backend_attempt_is_never_returned_when_its_marker_cannot_be_saved() {
        for started in [false, true] {
            let mut saved = pending_backend("dx12");
            saved["backend_trial"]["started"] = serde_json::json!(started);
            let graphics = saved.as_object().unwrap().clone();
            let error = prepare_backend_launch(graphics, true, |_| Err("fixture: write refused".into())).unwrap_err();
            assert_eq!(error, "fixture: write refused", "no selected backend escapes a failed transition");
        }

        let dir = scratch("backend-unreadable");
        let path = dir.join("graphics.json");
        for damaged in ["{", "[]", "null"] {
            std::fs::write(&path, damaged).unwrap();
            assert!(prepare_backend_start(&path, true).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged, "unreadable settings are never overwritten");
        }
        assert!(prepare_backend_start(&dir, true).is_err(), "a filesystem read failure is reported");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn oclp_relaunch_needs_the_signal_and_no_compat_variable() {
        use super::compat_wanted;
        let probed = std::cell::Cell::new(false);
        let probe = |found: bool| {
            let probed = &probed;
            move || {
                probed.set(true);
                found
            }
        };
        // The re-launched process has the variable: no probe, no second re-launch.
        assert!(!compat_wanted(true, probe(true)));
        assert!(!probed.get());
        // The OCLP NVRAM key is the signal.
        assert!(compat_wanted(false, probe(true)));
        // No signal: an ordinary Mac starts as it is.
        assert!(!compat_wanted(false, probe(false)));
    }

    #[test]
    fn switches_read_from_the_environment() {
        assert!(env_on(Some("1")) && env_on(Some("yes")) && !env_on(Some("0")) && !env_on(Some(" ")) && !env_on(None) && !env_on(Some("false")));
        assert!(cpu_renderer_env(Some("cpu")) && cpu_renderer_env(Some("Software")) && !cpu_renderer_env(Some("gpu")) && !cpu_renderer_env(None));
    }

    /// A watchdog-owned Mesa retry leaves Graphics restarts available; a user's API override keeps them refused.
    #[test]
    fn a_watchdog_mesa_retry_is_not_a_user_backend_override() {
        assert!(user_backend_override_from(Some("vulkan"), None));
        assert!(!user_backend_override_from(Some("gl"), Some("1")));
        assert!(user_backend_override_from(Some("vulkan"), Some("0")));
        assert!(!user_backend_override_from(None, Some("1")));
    }

    #[test]
    fn graphics_restart_clears_only_watchdog_owned_mesa_variables() {
        let mut command = std::process::Command::new("solidcraft");
        for variable in [SOFTWARE_GL_ENV, WGPU_BACKEND_ENV, "LIBGL_ALWAYS_SOFTWARE", "__EGL_VENDOR_LIBRARY_FILENAMES"] {
            command.env(variable, "value");
        }
        crate::clear_software_gl(&mut command, true);
        let env: std::collections::HashMap<_, _> =
            command.get_envs().map(|(name, value)| (name.to_os_string(), value.map(std::ffi::OsStr::to_os_string))).collect();
        for variable in [SOFTWARE_GL_ENV, WGPU_BACKEND_ENV, "LIBGL_ALWAYS_SOFTWARE", "__EGL_VENDOR_LIBRARY_FILENAMES"] {
            assert!(matches!(env.get(std::ffi::OsStr::new(variable)), Some(None)), "{variable} is cleared");
        }

        let mut command = std::process::Command::new("solidcraft");
        command.env(WGPU_BACKEND_ENV, "vulkan");
        crate::clear_software_gl(&mut command, false);
        let env: std::collections::HashMap<_, _> =
            command.get_envs().map(|(name, value)| (name.to_os_string(), value.map(std::ffi::OsStr::to_os_string))).collect();
        assert_eq!(env.get(std::ffi::OsStr::new(WGPU_BACKEND_ENV)).and_then(Option::as_deref), Some(std::ffi::OsStr::new("vulkan")));
    }

    #[test]
    fn settings_that_do_not_read_are_moved_aside_and_good_ones_stay() {
        let keys = ["solidcraft.prefs"];
        let d = scratch("check");
        // Good files (and an empty one) stay where they are.
        std::fs::write(d.join("app.ron"), r#"{"solidcraft.prefs": "{\"grid\":true}", "egui": "(anything)"}"#).unwrap();
        std::fs::write(d.join("graphics.json"), r#"{"msaa":4}"#).unwrap();
        assert!(check_settings(&d, &keys).is_empty());
        assert!(d.join("app.ron").is_file() && d.join("graphics.json").is_file());
        // Damaged RON, preferences that aren't JSON, a truncated graphics.json, non-UTF-8 bytes.
        for (name, text) in [
            ("app.ron", b"{\"solidcraft.prefs\": \"{\\\"gr".as_slice()),
            ("app.ron", br#"{"solidcraft.prefs": "not json"}"#.as_slice()),
            ("graphics.json", br#"{"msaa":"#.as_slice()),
            ("graphics.json", b"\xff\xfe\x00".as_slice()),
        ] {
            std::fs::write(d.join(name), text).unwrap();
            let notes = check_settings(&d, &keys);
            assert_eq!(notes.len(), 1, "{name}: {notes:?}");
            assert!(!d.join(name).exists(), "{name} moved");
            let kept: Vec<_> =
                std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{name}.bad-"))).collect();
            assert!(kept.iter().any(|e| std::fs::read(e.path()).unwrap() == text), "{name}: the bad file is kept");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #4164: two windows saving at once leave `app.ron` holding one whole save, never a short
    /// save with a longer one's tail behind it, and no temporary files. A window starting
    /// meanwhile reads one whole save too, reading the way a window does (`settings_file::read`).
    #[test]
    fn settings_saved_at_once_from_two_windows_stay_whole() {
        let keys = ["solidcraft.prefs"];
        let d = scratch("concurrent");
        let path = d.join("app.ron");
        let save = |size: usize| {
            std::collections::HashMap::from([
                ("solidcraft.prefs".to_string(), format!("{{\"grid\":{size}}}")),
                ("window".to_string(), "x".repeat(size)),
            ])
        };
        let (long, short) = (save(200_000), save(10));
        let whole = |text: &str| ron::from_str::<std::collections::HashMap<String, String>>(text).is_ok_and(|kv| kv == long || kv == short);
        crate::settings_file::save(&path, &short);
        let saving = std::sync::atomic::AtomicBool::new(true);
        let damaged = std::thread::scope(|s| {
            let reader = s.spawn(|| {
                let mut damaged = 0;
                while saving.load(std::sync::atomic::Ordering::Relaxed) {
                    damaged += usize::from(!crate::settings_file::read(&path).is_ok_and(|t| whole(&t)));
                }
                damaged
            });
            let writers: Vec<_> = [&long, &short, &long, &short]
                .into_iter()
                .map(|kv| {
                    s.spawn(|| {
                        for _ in 0..40 {
                            crate::settings_file::save(&path, kv);
                        }
                    })
                })
                .collect();
            writers.into_iter().for_each(|w| w.join().unwrap());
            saving.store(false, std::sync::atomic::Ordering::Relaxed);
            reader.join().unwrap()
        });
        assert_eq!(damaged, 0, "every read while saving found one whole save");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(whole(&text), "one whole save: {} bytes", text.len());
        assert!(check_settings(&d, &keys).is_empty(), "the file reads");
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, ["app.ron"], "no temporary files are left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_settings_save_the_system_refuses_leaves_no_temporary_file() {
        let d = scratch("refused-save");
        let path = d.join("app.ron");
        // A folder with something in it can't be replaced by a file, so every rename fails.
        std::fs::create_dir_all(path.join("inside")).unwrap();
        let saved = crate::settings_file::save(&path, &std::collections::HashMap::from([("k".to_string(), "v".to_string())]));
        assert!(!saved, "the save says it failed");
        assert!(path.join("inside").is_dir(), "what was there stays");
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, ["app.ron"], "no temporary files are left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn launches_that_never_got_a_window_are_counted_until_one_does() {
        let d = scratch("marker");
        assert_eq!(begin(&d), 0);
        assert_eq!(begin(&d), 1);
        assert_eq!(begin(&d), FAILED_STARTS_FOR_SAFE_MODE);
        started(&d);
        assert_eq!(begin(&d), 0);
        // A damaged marker counts as none.
        std::fs::write(d.join(MARKER), "zz").unwrap();
        assert_eq!(begin(&d), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #44712: a second start while the first still loads took the first for a failed launch.
    #[test]
    fn a_launch_beside_one_still_starting_does_not_count_it_as_failed() {
        let d = scratch("beside");
        let marker = || std::fs::read_to_string(d.join(MARKER)).ok();
        let first = begin_launch(&d, false);
        assert!(!first.beside && first.failed_starts == 0);
        for _ in 0..3 {
            let next = begin_launch(&d, false);
            assert!(next.beside && next.failed_starts == 0, "{next:?}");
        }
        assert_eq!(marker().as_deref(), Some("1"), "the marker stays the first launch's");
        // The first launch dies: it failed, and the next one says so.
        drop(first);
        let after = begin_launch(&d, false);
        assert!(!after.beside && after.failed_starts == 1, "{after:?}");
        // Beside that one, the launch that did die still counts.
        let next = begin_launch(&d, false);
        assert!(next.beside && next.failed_starts == 1, "{next:?}");
        // One started again after a crash judges the launch before it, gone or not.
        let again = begin_launch(&d, true);
        assert!(!again.beside && again.failed_starts == 2, "{again:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A start that comes between the first one's lock and its marker reads neither too early: the
    /// launch that did fail before both of them still counts.
    #[test]
    fn a_launch_beside_one_that_just_took_the_lock_waits_for_its_marker() {
        let d = scratch("just-locked");
        assert_eq!(begin(&d), 0, "this one dies");
        let lock = std::fs::File::create(d.join(LAUNCH_LOCK)).unwrap();
        lock.try_lock().unwrap();
        lock.set_modified(std::time::SystemTime::now() - STILL_STARTING).unwrap();
        let next = begin_launch_after(&d, false, || {
            lock.set_modified(std::time::SystemTime::now()).unwrap();
            assert_eq!(begin(&d), 1);
        });
        assert!(next.beside && next.failed_starts == 1, "{next:?}");
        drop(lock);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A launch that hangs keeps its lock: starting again must still lead to the software renderer.
    #[test]
    fn a_launch_that_starts_for_too_long_counts_as_failed() {
        let d = scratch("hangs");
        let first = begin_launch(&d, false);
        let lock = first.lock.as_ref().unwrap();
        lock.set_modified(std::time::SystemTime::now() - STILL_STARTING).unwrap();
        let next = begin_launch(&d, false);
        assert!(!next.beside && next.failed_starts == 1, "{next:?}");
        drop(first);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn safe_graphics_beside_a_launch_still_starting_is_full_unless_there_is_a_reason() {
        let mut record = SafeGraphics::default();
        assert_eq!(record.begin(false, true, false), None);
        assert_eq!(record.beside(false, true, false), None, "the trial under way is no failure");
        assert_eq!(record.beside(true, true, false), Some(SafeGraphicsReason::Failed));
        assert_eq!(record.beside(false, true, true), Some(SafeGraphicsReason::Asked));
        record.sticky = true;
        assert_eq!(record.beside(false, true, false), Some(SafeGraphicsReason::Sticky));
    }

    /// A launch that died after its window was up leaves no marker, only its trial, which the next
    /// launch takes. A start beside that one must not go back to the driver that failed.
    #[test]
    fn safe_graphics_beside_a_launch_put_there_by_a_failure_is_safe_too() {
        let mut record = SafeGraphics::default();
        assert_eq!(record.begin(false, true, false), None);
        assert_eq!(record.begin(false, true, false), Some(SafeGraphicsReason::Failed));
        assert_eq!(record.beside(false, true, false), Some(SafeGraphicsReason::Failed));
        assert_eq!(record.beside(true, false, false), None, "a launch driven by a tool is not judged, as in `begin`");
        // Safe graphics only asked for, with no failure behind it, is for that one launch.
        let mut asked = SafeGraphics { next: true, ..Default::default() };
        assert_eq!(asked.begin(false, true, false), Some(SafeGraphicsReason::Asked));
        assert_eq!(asked.beside(false, true, false), None);
    }

    #[test]
    fn a_launch_beside_one_trying_a_graphics_api_takes_the_one_before_and_changes_nothing() {
        let d = scratch("backend-beside");
        let path = d.join("graphics.json");
        std::fs::write(&path, pending_backend("dx12").to_string()).unwrap();
        for _ in 0..2 {
            let before = std::fs::read(&path).unwrap();
            let launch = backend_beside(&path).unwrap();
            assert_eq!(launch, BackendLaunch { backend: Some("dx12".into()), ..Default::default() });
            assert_eq!(std::fs::read(&path).unwrap(), before);
            // Then with the first launch's attempt under way.
            let _ = prepare_backend_start(&path, true).unwrap();
        }
        std::fs::write(&path, r#"{"backend":"gl"}"#).unwrap();
        assert_eq!(backend_beside(&path).unwrap().backend.as_deref(), Some("gl"), "a settled choice is used");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Closing the window from the starting page twice is not two failed starts (#1210); a close
    /// after a lost device still counts toward safe mode.
    #[test]
    fn closing_while_starting_is_not_a_failed_start_unless_the_app_closed_itself() {
        let d = scratch("closed-while-starting");
        for _ in 0..FAILED_STARTS_FOR_SAFE_MODE + 1 {
            assert_eq!(begin(&d), 0, "a user's close never counts");
            closed_while_starting(&d, true);
        }
        assert_eq!(begin(&d), 0);
        closed_while_starting(&d, false);
        assert_eq!(begin(&d), 1, "the device was lost: that start failed");
        closed_while_starting(&d, false);
        assert_eq!(begin(&d), FAILED_STARTS_FOR_SAFE_MODE);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #22530: the standard startup starts every backend, and the adapter it then picks on an
    /// older Intel GPU is OpenGL; without a hosted child surface (its creation failed)
    /// that window gets the system title bar too, while a hosted child surface keeps ours.
    #[test]
    fn an_opengl_adapter_picked_among_all_backends_gets_the_system_title_bar_only_without_child_host() {
        use eframe::wgpu::Backend;
        assert!(system_title_bar_for_adapter(true, Backend::Gl, false));
        assert!(!system_title_bar_for_adapter(true, Backend::Gl, true), "hosted child surface avoids the caption offset");
        for b in [Backend::Dx12, Backend::Vulkan, Backend::Metal, Backend::BrowserWebGpu, Backend::Noop] {
            assert!(!system_title_bar_for_adapter(true, b, false), "{b:?}");
            assert!(!system_title_bar_for_adapter(true, b, true), "{b:?}");
        }
        for b in [Backend::Gl, Backend::Vulkan, Backend::Metal] {
            assert!(!system_title_bar_for_adapter(false, b, false), "{b:?}");
            assert!(!system_title_bar_for_adapter(false, b, true), "{b:?}");
        }
    }

    #[test]
    fn the_message_names_the_settings_folder_and_safe_mode() {
        let m = no_window_message("no adapter", Some(Path::new("/x/SolidCraft")));
        assert!(m.contains("no adapter") && m.contains("/x/SolidCraft") && m.contains("--safe-mode"));
    }

    #[test]
    fn only_the_32_bit_app_on_64_bit_windows_is_told_to_install_the_64_bit_one() {
        let x64 = needs_64_bit_message("why", true, Some("AMD64")).unwrap();
        assert!(x64.contains("/solidcraft-windows-x64.msi") && x64.contains("why"), "{x64}");
        assert!(needs_64_bit_message("why", true, Some("ARM64")).unwrap().contains("/solidcraft-windows-arm64.msi"));
        assert_eq!(needs_64_bit_message("why", true, None), None, "a 32-bit PC can't run it");
        assert_eq!(needs_64_bit_message("why", false, Some("AMD64")), None, "already the 64-bit app");
    }

    #[test]
    fn logic_only_ticks_and_extra_ui_passes_do_not_finish_startup() {
        use eframe::App as _;

        let d = scratch("logic-only");
        assert_eq!(begin(&d), 0);
        let path = d.join("graphics.json");
        std::fs::write(&path, pending_backend("auto").to_string()).unwrap();
        let attempt = prepare_backend_start(&path, true).unwrap().attempt.unwrap();
        let ctx = egui::Context::default();
        let solve = solidcraft_ui_egui::SolveApp::new(solidcraft_engine_app::session(), solidcraft_ui_egui::Services::default());
        let mut app = crate::App {
            prefs_writer: crate::PrefsWriter::read(solve.prefs()),
            solve,
            setup: Default::default(),
            gpu_job: None,
            recovery: Default::default(),
            window_frames: 0,
            starting: Some(d.clone()),
            backend_attempt: Some((path.clone(), attempt)),
            safe_graphics_record: None,
            full_graphics_up: None,
            frames: 0,
            up: false,
            take_focus_unwanted: true,
            come_forward: crate::come_forward::ComeForward::default(),
            native_window: None,
            settings_input: false,
            gpu: None,
            unkept: Vec::new(),
            #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
            space_mouse: Some(crate::space_mouse::SpaceMouse::inactive()),
            #[cfg(target_os = "macos")]
            native_menu: None,
            nav_bridge: crate::nav_bridge::NavBridge::inactive(),
            openaxis: crate::openaxis::OpenAxis::inactive(),
            pointers: crate::winit_pointers::WinitPointers::default(),
            dialog_folder: crate::DialogFolder::default(),
            ctx: ctx.clone(),
            #[cfg(target_os = "windows")]
            window_move: crate::native_frame::WindowMove::default(),
            clear_stored_background: false,
            #[cfg(target_os = "windows")]
            wheel_gestures: solidcraft_ui_egui::WebWheelGestures::every_point_swipes(),
            #[cfg(target_os = "windows")]
            gl_surface_host: None,
            #[cfg(target_os = "windows")]
            gl_backend_active: false,
        };
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput::default();
        for _ in 0..3 {
            let _ = ctx.run_logic(&input, |ctx| app.logic(ctx, &mut frame));
            assert_eq!(app.frames, 0, "a logic-only update has not drawn a frame");
            assert_eq!(app.window_frames, 0, "logic alone cannot show or focus the starting window");
            assert!(app.starting.is_some());
            assert!(app.backend_attempt.is_some());
            assert!(backend_settings(&path).get(BACKEND_TRIAL).is_some());
            assert!(d.join(MARKER).exists(), "a launch without a drawn window still counts as failed");
        }

        // A staged startup can remain busy across control updates and painted starting pages.
        let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let setup_ready = ready.clone();
        app.setup = solidcraft_ui_egui::starting::Starting::default().until("", move |_, _| setup_ready.load(std::sync::atomic::Ordering::SeqCst));
        ctx.run_ui(input.clone(), |ui| {
            app.logic(ui.ctx(), &mut frame);
            app.ui(ui, &mut frame);
        })
        .drop_without_applying_deltas();
        assert_eq!(app.window_frames, 1);
        assert_eq!(app.frames, 0, "a starting page is not an app frame");
        assert!(app.backend_attempt.is_some());
        ready.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = ctx.run_logic(&input, |ctx| app.logic(ctx, &mut frame));
        assert!(app.setup.done(), "control updates can finish background setup");
        assert_eq!(app.frames, 0, "finishing setup does not present an app frame");
        assert!(d.join(MARKER).exists());

        // Layout may discard its first pass: two UI calls still make only one drawn frame.
        ctx.options_mut(|options| options.max_passes = 2.try_into().unwrap());
        let mut passes = 0;
        ctx.run_ui(input.clone(), |ui| {
            app.logic(ui.ctx(), &mut frame);
            app.ui(ui, &mut frame);
            passes += 1;
            ui.ctx().request_discard("exercise another layout pass during startup");
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
        assert_eq!(app.frames, 1);
        assert!(d.join(MARKER).exists(), "the first frame must be presented before startup completes");
        assert!(app.backend_attempt.is_some());
        assert!(backend_settings(&path).get(BACKEND_TRIAL).is_some());

        for _ in 0..3 {
            let _ = ctx.run_logic(&input, |ctx| app.logic(ctx, &mut frame));
            assert_eq!(app.frames, 1);
            assert!(d.join(MARKER).exists());
        }
        ctx.run_ui(input, |ui| {
            app.logic(ui.ctx(), &mut frame);
            app.ui(ui, &mut frame);
        })
        .drop_without_applying_deltas();
        assert_eq!(app.frames, 2);
        assert!(app.starting.is_none());
        assert!(app.backend_attempt.is_none());
        assert!(backend_settings(&path).get(BACKEND_TRIAL).is_none());
        assert!(!d.join(MARKER).exists(), "the second drawn frame completes startup");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_software_adapter_is_preferred_and_its_absence_is_an_error_not_a_panic() {
        assert!(pick_cpu_adapter(&[], None).unwrap_err().contains("none"));
        // The software renderer starts D3D12 alone on Windows (WARP), not every backend, so the
        // test doesn't load the OpenGL driver either (#1156).
        let options = crate::wgpu_options(true, None);
        let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &options.wgpu_setup else { panic!("the software renderer makes its own device") };
        let backends = setup.instance_descriptor.backends;
        if cfg!(target_os = "windows") && std::env::var_os(WGPU_BACKEND_ENV).is_none() {
            assert_eq!(backends, eframe::wgpu::Backends::DX12);
        }
        let mut desc = solidcraft_viewport_gpu::instance_descriptor_from_env();
        desc.backends = backends;
        let instance = eframe::wgpu::Instance::new(desc);
        let adapters = pollster::block_on(instance.enumerate_adapters(backends));
        if adapters.is_empty() {
            return;
        }
        let picked = pick_cpu_adapter(&adapters, None).unwrap();
        if adapters.iter().any(|a| a.get_info().device_type == eframe::wgpu::DeviceType::Cpu) {
            assert_eq!(picked.get_info().device_type, eframe::wgpu::DeviceType::Cpu);
        }
    }

    /// Automatic is D3D12 alone on Windows and eframe's own backends elsewhere; a Preferences
    /// choice names them, `WGPU_BACKEND` wins over it, and the software renderer starts D3D12
    /// alone on Windows.
    #[test]
    fn automatic_is_d3d12_alone_on_windows_and_a_choice_or_the_software_renderer_names_the_rest() {
        use eframe::wgpu::Backends;
        for windows in [true, false] {
            for automatic in [None, Some(""), Some("auto"), Some(" Auto "), Some("nonsense")] {
                let expected = windows.then_some(Backends::DX12);
                assert_eq!(window_backends(windows, false, false, automatic), expected, "{automatic:?} on Windows {windows}");
            }
            assert_eq!(window_backends(windows, false, false, Some("vulkan")), Some(Backends::VULKAN));
            assert_eq!(window_backends(windows, false, false, Some(" DX12 ")), Some(Backends::DX12));
            assert_eq!(window_backends(windows, false, false, Some("vulkan,gl")), Some(Backends::VULKAN | Backends::GL));
            assert_eq!(window_backends(windows, true, false, Some("vulkan")), None, "WGPU_BACKEND wins");
            assert_eq!(window_backends(windows, true, true, None), None, "WGPU_BACKEND wins over the software renderer too");
            assert_eq!(window_backends(windows, false, false, Some("cpu")), windows.then_some(Backends::DX12), "the software renderer is not an API");
        }
        assert_eq!(window_backends(true, false, true, Some("vulkan")), Some(Backends::DX12), "WARP");
        assert_eq!(window_backends(false, false, true, None), None, "lavapipe, llvmpipe: wgpu's own set");
    }

    /// A named adapter that isn't there falls back to the one wgpu's high-performance request
    /// would pick, never to nothing.
    #[test]
    fn a_missing_named_adapter_falls_back_to_wgpus_pick() {
        use eframe::wgpu::DeviceType;
        let choice = |name: &str, compatible| AdapterChoice { name: name.into(), compatible };
        let choices = [choice("WARP", true), choice("Intel UHD", true), choice("RTX", false), choice("Radeon", true)];
        let types = [DeviceType::Cpu, DeviceType::IntegratedGpu, DeviceType::DiscreteGpu, DeviceType::DiscreteGpu];
        assert_eq!(choose_adapter(&choices, None, Some("Missing GPU")), None);
        assert_eq!(best_adapter(&choices, &types), Some(3), "the discrete GPU that can draw the window");
        assert_eq!(best_adapter(&choices[..2], &types[..2]), Some(1));
        assert_eq!(best_adapter(&choices[..1], &types[..1]), Some(0));
        assert_eq!(best_adapter(&[choice("RTX", false)], &[DeviceType::DiscreteGpu]), None);
        assert_eq!(best_adapter(&[], &[]), None);
    }

    #[test]
    fn the_fallback_note_stays_on_one_bounded_line() {
        let note = fallback_note("", "Could not create\nthe renderer");
        assert!(note.contains("trying the software renderer"), "{note}");
        assert!(!note.contains('\n'));
        let long = fallback_note(&"x".repeat(10_000), &"y".repeat(10_000));
        assert!(long.chars().count() <= 4096);
    }
}
