//! The graphics start-up test: before the window and its graphics device are made, a child
//! process (this same program, run as `solidcraft --gpu-probe <api>`) makes the device the window
//! would get, draws one small picture off screen and reads it back. A driver that crashes, hangs
//! or draws nothing then takes down the child, not the app: the app opens on the software
//! renderer and says why, with a Try again button. Firefox tests its GPU the same way.
//!
//! - The child makes exactly what the window makes (the same `wgpu_options`: API, adapter choice
//!   and device request). It opens no window, installs no crash handler, and reads but never
//!   writes the settings; nothing of the user's is touched.
//! - A passing (or failing) result is kept in the settings folder ([`RECORD`]) for this app
//!   version and the system's graphics drivers ([`drivers_fingerprint`]), so launches after the
//!   first don't wait for the test. An update of the app or a driver, or a launch that failed or
//!   lost its device ([`forget`]), tests again. A window that opened on another adapter than the
//!   test's keeps the window's ([`confirm`]). No adapter or device for the API at all is not
//!   kept: the window would get none either, and the app already starts once more on software.
//! - `SOLIDCRAFT_GPU_PROBE=off` skips the test, `=always` runs it even when a result is kept. The
//!   software renderer chosen any other way (safe mode, `SOLIDCRAFT_RENDERER=cpu`, the `cpu` API)
//!   needs no test, and neither does an API named by `WGPU_BACKEND`, used as it is. The API the
//!   test runs is the one the window would start (the user's choice in Preferences, or the
//!   default); only the software renderer replaces it. One step is added for Automatic on
//!   Windows: when Direct3D 12 offers only WARP (no GPU), OpenGL's GPU is tested next, and a
//!   pass there starts the window on OpenGL ([`opengl_after_d3d12`], [`window_api`]). WARP chosen
//!   by name in Preferences › Graphics is kept: no OpenGL step. The 32-bit Windows program also
//!   takes that step when Direct3D 12 fails to draw ([`opengl_after_failure`]).
//! - A crash or a failure is kept; a test that runs out of time ([`TIMEOUT`]) is kept only when it
//!   does so twice in a row, since a busy machine can be slow.
//! - A test that can't run at all (no program to start) is not a failure: the app starts as
//!   before.

use std::io::{BufRead as _, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The argument that runs this program as the start-up test (before anything else in `main`).
pub const ARG: &str = "--gpu-probe";
/// `off`: no test; `always`: test even when a result is kept.
pub const ENV: &str = "SOLIDCRAFT_GPU_PROBE";
/// Tests only: the child `crash`es, `hang`s, `fail`s or `pass`es (`pass-gl`: on OpenGL) without
/// touching the GPU.
pub const FAKE_ENV: &str = "SOLIDCRAFT_GPU_PROBE_FAKE";
/// How long the child may take, in milliseconds ([`TIMEOUT`] when unset).
pub const TIMEOUT_ENV: &str = "SOLIDCRAFT_GPU_PROBE_TIMEOUT_MS";
/// The kept result, in the settings folder beside `graphics.json`.
pub use solidcraft_ui_egui::safe_graphics::PROBE_RECORD as RECORD;
/// How long the child may take before it counts as hung.
pub const TIMEOUT: Duration = Duration::from_secs(6);
/// The longest time limit `TIMEOUT_ENV` can set, in milliseconds.
pub const MAX_TIMEOUT_MS: u64 = 60_000;
/// The child's answer starts with this, on its standard output.
const ANSWER: &str = "solidcraft-gpu-probe";
/// The most of the child's output read (a driver may print a lot).
const MAX_OUTPUT: usize = 16 * 1024;
/// The colour the child draws (RGBA8), checked when it reads the picture back.
const PROBE_COLOUR: [u8; 4] = [64, 128, 192, 255];
const PROBE_SIZE: u32 = 16;

/// What `SOLIDCRAFT_GPU_PROBE` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Test unless a result for this version and these drivers is kept.
    Auto,
    /// Test every launch.
    Always,
    /// Never test.
    Off,
}

impl Mode {
    pub fn read(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("0" | "off" | "false" | "no") => Self::Off,
            Some("always" | "force") => Self::Always,
            _ => Self::Auto,
        }
    }
}

/// How one run of the child went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It drew and read back the picture, on this adapter ([`adapter_summary`]).
    Passed(String),
    /// It drew and read back the picture on OpenGL after retrying with `GlFenceBehavior::AutoFinish`
    /// because `glClientWaitSync` timed out on this driver (#30977).
    PassedAutoFinish(String),
    /// It crashed or failed, and why.
    Failed(String),
    /// It did not finish in time. Once is kept only for the next launch to test again (a busy
    /// machine can be slow); twice in a row is kept as a failure.
    Hung(String),
    /// It could not be run at all (not a graphics failure).
    Unavailable(String),
}

/// The kept result for one key ([`key`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub key: String,
    pub passed: bool,
    /// The adapter it passed on, or why it failed.
    pub detail: String,
    /// It failed by not finishing in time, once: the next launch tests again.
    pub hung: bool,
    /// OpenGL fences timed out during the probe; the driver passed with `GlFenceBehavior::AutoFinish`.
    pub gl_auto_finish: bool,
}

impl Record {
    pub fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let key = value.get("key")?.as_str()?.to_string();
        let passed = value.get("passed")?.as_bool()?;
        let detail = value.get("detail").and_then(serde_json::Value::as_str).unwrap_or_default().chars().take(1024).collect();
        let hung = value.get("hung").and_then(serde_json::Value::as_bool).unwrap_or(false);
        let gl_auto_finish = value.get("gl_auto_finish").and_then(serde_json::Value::as_bool).unwrap_or(false);
        Some(Self { key, passed, detail, hung, gl_auto_finish })
    }

    pub fn to_json(&self) -> String {
        if self.gl_auto_finish {
            serde_json::json!({
                "key": self.key,
                "passed": self.passed,
                "detail": self.detail,
                "hung": self.hung,
                "gl_auto_finish": true
            })
            .to_string()
        } else {
            serde_json::json!({ "key": self.key, "passed": self.passed, "detail": self.detail, "hung": self.hung }).to_string()
        }
    }
}

/// What this launch does after the test.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// The graphics driver failed the test (now or as kept): start on the software renderer.
    pub software: bool,
    /// Why, for the log and Preferences › Graphics.
    pub why: Option<String>,
    /// The kept result to check against the window's adapter ([`confirm`]), when one passed.
    pub confirm: Option<PathBuf>,
    /// The adapter it passed on ([`adapter_summary`]), kept or tested now.
    pub adapter: Option<String>,
    /// OpenGL fences timed out during the probe; start OpenGL with `GlFenceBehavior::AutoFinish`.
    pub gl_auto_finish: bool,
    /// How long this launch waited for the test (zero when a kept result was used).
    pub waited: Duration,
}

/// The kept result's key: the app's version and commit, the drivers' fingerprint, and what picks
/// the API and adapter (the launch's API choice and wgpu's own environment variables).
pub fn key(build: &str, drivers: &str, backend: Option<&str>, environment: &[(impl AsRef<str>, Option<String>)]) -> String {
    let mut key = format!("{build}|{drivers}|api={}", backend.unwrap_or("auto"));
    for (name, value) in environment {
        if let Some(value) = value {
            key.push_str(&format!("|{}={value}", name.as_ref()));
        }
    }
    key
}

/// The environment variables that change what wgpu starts or picks, or which driver the system
/// loads for it: every `WGPU_` one (egui-wgpu reads a long, growing list, #30736), and those of
/// PRIME offload, the Vulkan and GL vendor libraries and Mesa's device choice.
pub fn wgpu_environment() -> Vec<(String, Option<String>)> {
    environment_from(std::env::vars_os().map(|(name, value)| (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned())))
}

/// [`wgpu_environment`] out of `vars`, sorted by name; blank values are left out.
fn environment_from(vars: impl Iterator<Item = (String, String)>) -> Vec<(String, Option<String>)> {
    const OTHERS: [&str; 8] = [
        "DRI_PRIME",
        "__NV_PRIME_RENDER_OFFLOAD",
        "__GLX_VENDOR_LIBRARY_NAME",
        "__EGL_VENDOR_LIBRARY_FILENAMES",
        "VK_ICD_FILENAMES",
        "VK_DRIVER_FILES",
        "MESA_VK_DEVICE_SELECT",
        "LIBGL_ALWAYS_SOFTWARE",
    ];
    let mut kept: Vec<_> = vars
        .filter(|(name, value)| (name.starts_with("WGPU_") || OTHERS.contains(&name.as_str())) && !value.trim().is_empty())
        .map(|(name, value)| (name, Some(value)))
        .collect();
    kept.sort();
    kept
}

/// Decide from the kept result, or by running the test (`run`), and what to keep after
/// (`Some(None)`: forget the kept result; `None`: leave it as it is).
pub fn decide(
    mode: Mode,
    kept: Option<&Record>,
    key: &str,
    previous_failed: bool,
    run: impl FnOnce() -> Outcome,
) -> (Choice, Option<Option<Record>>) {
    if mode == Mode::Off {
        return (Choice::default(), None);
    }
    // A launch that failed or lost its device: whatever was kept, test again.
    let kept = kept.filter(|r| r.key == key && mode == Mode::Auto && !previous_failed);
    // The last test hung once: this one tests again, and a second hang is kept.
    let hung_before = kept.is_some_and(|r| r.hung);
    if let Some(record) = kept.filter(|r| !r.hung) {
        let choice = if record.passed {
            Choice { confirm: Some(PathBuf::new()), adapter: Some(record.detail.clone()), gl_auto_finish: record.gl_auto_finish, ..Choice::default() }
        } else {
            Choice { software: true, why: Some(record.detail.clone()), ..Choice::default() }
        };
        return (choice, None);
    }
    let started = Instant::now();
    let outcome = run();
    let waited = started.elapsed();
    match outcome {
        Outcome::Passed(adapter) => (
            Choice { confirm: Some(PathBuf::new()), adapter: Some(adapter.clone()), waited, ..Choice::default() },
            Some(Some(Record { key: key.to_string(), passed: true, detail: adapter, hung: false, gl_auto_finish: false })),
        ),
        Outcome::PassedAutoFinish(adapter) => (
            Choice { confirm: Some(PathBuf::new()), adapter: Some(adapter.clone()), gl_auto_finish: true, waited, ..Choice::default() },
            Some(Some(Record { key: key.to_string(), passed: true, detail: adapter, hung: false, gl_auto_finish: true })),
        ),
        Outcome::Failed(why) => (
            Choice { software: true, why: Some(why.clone()), waited, ..Choice::default() },
            Some(Some(Record { key: key.to_string(), passed: false, detail: why, hung: false, gl_auto_finish: false })),
        ),
        Outcome::Hung(why) => (
            Choice { software: true, why: Some(why.clone()), waited, ..Choice::default() },
            Some(Some(Record { key: key.to_string(), passed: false, detail: why, hung: !hung_before, gl_auto_finish: false })),
        ),
        // Not the driver's fault: start as before, and test again next launch.
        // A first hang kept for this launch is forgotten too: the hang was not seen twice in a row.
        Outcome::Unavailable(_) => (Choice { waited, ..Choice::default() }, (previous_failed || hung_before).then_some(None)),
    }
}

/// The API name that starts OpenGL ([`opengl_after_d3d12`]).
pub const OPENGL: &str = "gl";

/// Automatic (no API chosen in Preferences, `backend`), as the window starts it.
fn automatic(backend: Option<&str>) -> bool {
    crate::startup::chosen_backends(backend).is_none() && !crate::startup::cpu_renderer_env(backend)
}

/// Whether the test, having drawn on Direct3D 12's `d3d12` adapter, tries OpenGL on the GPU
/// next. Automatic on Windows starts Direct3D 12 alone (`startup::window_backends`), and wgpu
/// offers no Direct3D 12 adapter for a GPU below resource binding tier 2 or without shader model
/// 6 (Intel Haswell and Broadwell, such as the HD Graphics 5500, #25570), so only WARP, the
/// software one, is left there. Only then, and only for Automatic on Windows, is OpenGL tried;
/// any GPU on Direct3D 12 is kept as it is, and WARP stays when OpenGL has no GPU either.
/// `named`: the Direct3D 12 adapter is the graphics card chosen in Preferences ([`is_named`]).
/// WARP chosen there is kept too: OpenGL has no such card and would take the GPU instead.
pub fn opengl_after_d3d12(windows: bool, backend: Option<&str>, d3d12: eframe::wgpu::DeviceType, named: bool) -> bool {
    windows && automatic(backend) && d3d12 == eframe::wgpu::DeviceType::Cpu && !named
}

/// Whether the test's adapter (`summary`, as [`adapter_summary`] writes it) is the graphics card
/// named in Preferences › Graphics (`adapter`), matched as start-up matches it
/// (`prefs::same_graphics_card`).
pub fn is_named(summary: &str, adapter: Option<&str>) -> bool {
    let Some(adapter) = adapter.map(str::trim).filter(|a| !a.is_empty()) else { return false };
    let name = summary.split_once(' ').map_or("", |(_, rest)| rest.split_once(" [").map_or(rest, |(name, _)| name));
    solidcraft_ui_egui::prefs::same_graphics_card(adapter, name)
}

/// The API the window starts in place of `backend`: OpenGL when Automatic on Windows passed the
/// test on OpenGL (`passed_on`, the test's adapter: [`opengl_after_d3d12`] took it), else
/// `None`, the window starts as chosen.
pub fn window_api(windows: bool, backend: Option<&str>, passed_on: Option<&str>) -> Option<&'static str> {
    let on_opengl = passed_on.is_some_and(|adapter| adapter.starts_with(&format!("{:?} ", eframe::wgpu::Backend::Gl)));
    (windows && automatic(backend) && on_opengl).then_some(OPENGL)
}

/// Whether the test tries OpenGL after Direct3D 12 made a device and then failed to draw: only in
/// the 32-bit Windows program (`startup::PROGRAM_32_BIT`), for Automatic and the software renderer.
/// Nowhere else: there a failure is the driver's own, and the software renderer works.
pub fn opengl_after_failure(program_32_bit: bool, backend: Option<&str>) -> bool {
    program_32_bit && (automatic(backend) || crate::startup::cpu_renderer_env(backend))
}

/// The test of the software renderer, for the 32-bit Windows program ([`opengl_after_failure`]).
/// Not kept: it runs only on the launches that would draw with it.
pub fn run_software() -> Outcome {
    if Mode::read(std::env::var(ENV).ok().as_deref()) == Mode::Off {
        return Outcome::Unavailable("the start-up test is off".into());
    }
    let timeout = timeout(std::env::var(TIMEOUT_ENV).ok().as_deref());
    match std::env::current_exe() {
        Ok(exe) => {
            let mut command = std::process::Command::new(exe);
            command.arg(ARG).arg("cpu").env_remove("SOLIDCRAFT_WATCHDOG_CHILD");
            run_child(command, timeout)
        }
        Err(e) => Outcome::Unavailable(format!("no program to run: {e}")),
    }
}

/// How the window starts, once the tests are done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    /// On the software renderer.
    pub software: bool,
    /// This launch is the software one, also when OpenGL then took its place: a window that fails
    /// is reported (`no_window`), not started on software again, which would end up here without
    /// end.
    pub tried_software: bool,
    /// The API in place of the chosen one ([`window_api`]).
    pub opengl: Option<&'static str>,
    pub gl_auto_finish: bool,
}

impl Start {
    /// The 32-bit program's software launch after its test ([`run_software`]): on OpenGL when that
    /// is what drew, else as it was. `Err`: nothing draws, and why.
    pub fn after_software_test(self, outcome: Outcome) -> Result<Self, String> {
        let (adapter, gl_auto_finish) = match outcome {
            Outcome::Passed(adapter) => (adapter, false),
            Outcome::PassedAutoFinish(adapter) => (adapter, true),
            Outcome::Failed(why) => return Err(why),
            Outcome::Hung(_) | Outcome::Unavailable(_) => return Ok(self),
        };
        let Some(api) = window_api(true, None, Some(&adapter)) else { return Ok(self) };
        log::warn!("graphics: the software renderer can't draw in the 32-bit app; starting {api} on {adapter}");
        Ok(Self { software: false, opengl: Some(api), gl_auto_finish, ..self })
    }
}

/// The start-up test for this launch, before the window's graphics device: `backend` is the API
/// choice the window gets (`wgpu_options`' `preference`), `settings` the settings folder.
/// `adapter` is the adapter named in Preferences › Graphics.
pub fn run_for_launch(settings: Option<&Path>, backend: Option<&str>, adapter: Option<&str>, build: &str, previous_failed: bool) -> Choice {
    let mut mode = Mode::read(std::env::var(ENV).ok().as_deref());
    // `WGPU_BACKEND` names the API outright: it is used as it is, untested, as a failed window
    // with it is reported, not retried (`no_window`).
    if std::env::var(crate::startup::WGPU_BACKEND_ENV).is_ok_and(|v| !v.trim().is_empty()) {
        mode = Mode::Off;
    }
    // OpenGL chosen on Linux: the child has no window system connection to give EGL, so it would
    // test another EGL setup than the window gets.
    if mode == Mode::Auto && cfg!(all(unix, not(target_os = "macos"))) && backend.is_some_and(|b| b.trim().eq_ignore_ascii_case("gl")) {
        mode = Mode::Off;
    }
    let path = settings.map(|dir| dir.join(RECORD));
    let kept = path.as_deref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Record::parse(&t));
    let mut environment = wgpu_environment();
    environment.push(("adapter".to_string(), adapter.map(str::to_string).filter(|a| !a.trim().is_empty())));
    let key = key(build, &drivers_fingerprint(), backend, &environment);
    let timeout = timeout(std::env::var(TIMEOUT_ENV).ok().as_deref());
    let (mut choice, keep) = decide(mode, kept.as_ref(), &key, previous_failed, || match std::env::current_exe() {
        Ok(exe) => {
            let mut command = std::process::Command::new(exe);
            // The running program itself, even inside an AppImage: its mount lives as long as
            // this process, which waits for the child. The child is never a watchdog's child.
            command.arg(ARG).arg(backend.unwrap_or("")).env_remove("SOLIDCRAFT_WATCHDOG_CHILD");
            run_child(command, timeout)
        }
        Err(e) => Outcome::Unavailable(format!("no program to run: {e}")),
    });
    if let (Some(path), Some(keep)) = (&path, keep) {
        let written = match keep {
            Some(record) => solidcraft_engine::io::safe_write::write_atomic(path, record.to_json().as_bytes(), false).map_err(|e| e.to_string()),
            None => match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            },
        };
        if let Err(reason) = written {
            log::warn!("graphics: the start-up test's result was not kept: {reason}");
        }
    }
    choice.confirm = choice.confirm.and(path);
    choice
}

/// A launch failed to come up or lost its device: forget the kept result, so the next launch that
/// starts on the graphics driver tests it again (this one may be on the software renderer).
pub fn forget(settings: Option<&Path>) {
    if let Some(path) = settings.map(|dir| dir.join(RECORD))
        && let Err(e) = std::fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("graphics: the start-up test's result was not forgotten: {e}");
    }
}

/// The child's time limit: `TIMEOUT_ENV` in milliseconds (half a second to a minute), else [`TIMEOUT`].
pub fn timeout(value: Option<&str>) -> Duration {
    value.and_then(|v| v.trim().parse::<u64>().ok()).map_or(TIMEOUT, |ms| Duration::from_millis(ms.clamp(500, MAX_TIMEOUT_MS)))
}

/// Why a test that ran out of `timeout` failed, and how a slow but working driver can be given
/// longer (#29000).
pub fn hung_reason(timeout: Duration) -> String {
    format!(
        "the graphics driver did not finish its start-up test in {} s; a slow driver can be given longer with \
         {TIMEOUT_ENV}=<milliseconds>, up to {MAX_TIMEOUT_MS}",
        timeout.as_secs_f32()
    )
}

/// Run the test's child (`command`, which must print [`ANSWER`] lines) for at most `timeout`.
pub fn run_child(mut command: std::process::Command, timeout: Duration) -> Outcome {
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        // No console window for the child.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Outcome::Unavailable(format!("the test could not start: {e}")),
    };
    let (send, answer) = std::sync::mpsc::channel::<String>();
    if let Some(stdout) = child.stdout.take() {
        let reader = std::thread::Builder::new().name("gpu probe output".into()).spawn(move || {
            // Bytes, not text: a driver may print anything before the answer. The answer is sent
            // the moment it is read; everything is drained until the child ends (a line is read
            // at most `MAX_OUTPUT` bytes at a time), so the child never blocks on a full pipe.
            let mut reader = std::io::BufReader::new(stdout);
            let mut line = Vec::new();
            let mut sent = false;
            loop {
                line.clear();
                match reader.by_ref().take(MAX_OUTPUT as u64).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let text = String::from_utf8_lossy(&line);
                if !sent && let Some(at) = text.find(ANSWER) {
                    sent = send.send(text.get(at..).unwrap_or_default().trim_end().to_string()).is_ok();
                }
            }
        });
        if let Err(e) = reader {
            end(child);
            return Outcome::Unavailable(format!("the test's output could not be read: {e}"));
        }
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            Ok(None) => {
                end(child);
                return Outcome::Hung(hung_reason(timeout));
            }
            Err(e) => {
                log::warn!("graphics: the start-up test could not be waited for: {e}");
                break None;
            }
        }
    };
    // The answer is read as it comes; a child that ended has said all it will in a moment.
    let line = answer.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
    let said = line.strip_prefix(ANSWER).map(str::trim).unwrap_or_default();
    // It drew and read back the picture: a pass, even if the driver then failed on the way out.
    if let Some(adapter) = said.strip_prefix("ok-auto-finish ") {
        if let Some(status) = status.filter(|s| !s.success()) {
            log::warn!("graphics: the start-up test passed, then its process ended with {}", describe(&status));
        }
        return Outcome::PassedAutoFinish(adapter.trim().to_string());
    }
    if let Some(adapter) = said.strip_prefix("ok ") {
        if let Some(status) = status.filter(|s| !s.success()) {
            log::warn!("graphics: the start-up test passed, then its process ended with {}", describe(&status));
        }
        return Outcome::Passed(adapter.trim().to_string());
    }
    let Some(status) = status else {
        end(child);
        return Outcome::Unavailable("the test could not be waited for".into());
    };
    if let Some(why) = said.strip_prefix("unavailable ") {
        return Outcome::Unavailable(why.trim().to_string());
    }
    if let Some(why) = said.strip_prefix("fail ") {
        return Outcome::Failed(format!("the graphics driver failed its start-up test: {}", why.trim()));
    }
    Outcome::Failed(format!("the graphics driver crashed during its start-up test ({})", describe(&status)))
}

/// Stop `child` and reap it on a thread of its own, never waiting here: a process stuck inside a
/// kernel driver call ends only when that call returns, which may be never.
fn end(mut child: std::process::Child) {
    let _ = child.kill();
    let _ = std::thread::Builder::new().name("gpu probe reaper".into()).spawn(move || {
        let _ = child.wait();
    });
}

fn describe(status: &std::process::ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        if let Some(signal) = status.signal() {
            return format!("signal {signal}");
        }
    }
    match status.code() {
        #[allow(clippy::cast_sign_loss)]
        Some(code) if cfg!(target_os = "windows") => format!("exit code 0x{:08X}", code as u32),
        Some(code) => format!("exit code {code}"),
        None => "no exit code".into(),
    }
}

/// One line naming an adapter and its driver, the same for the test and the window.
pub fn adapter_summary(info: &eframe::wgpu::AdapterInfo) -> String {
    let line = format!(
        "{:?} {} [{:04x}:{:04x}] {:?} driver {} {}",
        info.backend, info.name, info.vendor, info.device, info.device_type, info.driver, info.driver_info
    );
    line.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(512).collect()
}

/// The window opened on `info`: when the kept result passed on another adapter or driver (an
/// update the fingerprint missed, a window surface that picks another GPU than the surfaceless
/// test), the record names the window's from now on. The window made its device on it, and a
/// launch that fails on it later forgets the record ([`forget`]).
pub fn confirm(path: &Path, info: &eframe::wgpu::AdapterInfo) {
    let Some(mut record) = std::fs::read_to_string(path).ok().and_then(|t| Record::parse(&t)) else { return };
    let window = adapter_summary(info);
    if record.passed && record.detail != window {
        log::info!("graphics: the window runs on {window}, not {} as tested; keeping the window's", record.detail);
        record.detail = window;
        if let Err(e) = solidcraft_engine::io::safe_write::write_atomic(path, record.to_json().as_bytes(), false) {
            log::warn!("graphics: the start-up test's result was not updated: {e}");
        }
    }
}

/// Something that changes when a graphics driver is installed or updated, read without loading
/// any driver (the point of the test is that loading one may crash).
pub fn drivers_fingerprint() -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut parts: Vec<String> = Vec::new();
    let stamp = |path: &Path| -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        Some(format!("{}:{}:{modified}", path.display(), meta.len()))
    };
    let listing = |dir: &Path, parts: &mut Vec<String>| {
        parts.extend(stamp(dir));
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut names: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            names.sort();
            parts.extend(names.iter().take(64).filter_map(|p| stamp(p)));
        }
    };
    if cfg!(target_os = "windows") {
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        // A driver install adds a folder to the driver store; a Windows update replaces these.
        parts.extend(stamp(&root.join(r"System32\DriverStore\FileRepository")));
        for dll in ["d3d12.dll", "d3d12core.dll", "dxgi.dll", "vulkan-1.dll", "opengl32.dll"] {
            parts.extend(stamp(&root.join("System32").join(dll)));
        }
    } else if cfg!(target_os = "macos") {
        // The graphics drivers come with the system.
        parts.extend(std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").ok());
    } else {
        parts.extend(std::fs::read_to_string("/proc/sys/kernel/osrelease").ok());
        if let Ok(cards) = std::fs::read_dir("/sys/class/drm") {
            let mut cards: Vec<PathBuf> = cards.flatten().map(|e| e.path()).filter(|p| p.join("device/vendor").exists()).collect();
            cards.sort();
            for card in cards.iter().take(8) {
                for file in ["device/vendor", "device/device"] {
                    parts.extend(std::fs::read_to_string(card.join(file)).ok().map(|s| s.trim().to_string()));
                }
                parts.extend(std::fs::read_link(card.join("device/driver")).ok().map(|p| p.display().to_string()));
            }
        }
        for module in ["nvidia", "amdgpu", "i915", "xe", "nouveau", "radeon"] {
            parts.extend(std::fs::read_to_string(format!("/sys/module/{module}/version")).ok());
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut dirs: Vec<PathBuf> =
            ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d", "/usr/local/share/vulkan/icd.d", "/usr/share/glvnd/egl_vendor.d"]
                .into_iter()
                .map(PathBuf::from)
                .collect();
        dirs.extend(home.map(|h| h.join(".local/share/vulkan/icd.d")));
        // Manifests named outright, and the driver library each manifest loads (a library
        // replaced under an unchanged manifest is a driver update too).
        let mut manifests: Vec<PathBuf> = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES"]
            .into_iter()
            .filter_map(std::env::var_os)
            .flat_map(|list| std::env::split_paths(&list).collect::<Vec<_>>())
            .collect();
        for dir in &dirs {
            if let Ok(entries) = std::fs::read_dir(dir) {
                manifests.extend(entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")));
            }
        }
        manifests.sort();
        manifests.dedup();
        for manifest in manifests.iter().take(64) {
            parts.extend(stamp(manifest));
            let library = std::fs::read_to_string(manifest)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|json| json.pointer("/ICD/library_path").and_then(serde_json::Value::as_str).map(PathBuf::from))
                .filter(|path| path.is_absolute());
            parts.extend(library.as_deref().and_then(stamp));
        }
        // Flatpak's GL extensions.
        dirs.extend(["/usr/lib/x86_64-linux-gnu/GL", "/usr/lib/aarch64-linux-gnu/GL"].into_iter().map(PathBuf::from));
        for dir in &dirs {
            listing(dir, &mut parts);
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Switches an OpenGL configuration to `GlFenceBehavior::AutoFinish` unless the user explicitly
/// overrode `WGPU_GL_FENCE_BEHAVIOR`.
pub fn apply_gl_auto_finish(config: &mut eframe::egui_wgpu::WgpuConfiguration) {
    if eframe::wgpu::GlFenceBehavior::from_env().is_some() {
        return;
    }
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup {
        setup.instance_descriptor.backend_options.gl.fence_behavior = eframe::wgpu::GlFenceBehavior::AutoFinish;
    }
}

/// The child: `args` follow [`ARG`] (the API choice, maybe empty); `adapter` is the graphics card
/// named in Preferences › Graphics. Prints one [`ANSWER`] line and ends the process; never returns.
pub fn child(args: &[String], adapter: Option<&str>, options: impl Fn(Option<&str>) -> eframe::egui_wgpu::WgpuConfiguration) -> ! {
    #[cfg(target_os = "windows")]
    crate::native_crash::quiet_child();
    let say = |line: String| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{ANSWER} {line}");
        let _ = out.flush();
    };
    // A parent that went away never leaves this running: it ends itself well after its time.
    let limit = timeout(std::env::var(TIMEOUT_ENV).ok().as_deref()).saturating_mul(2);
    let _ = std::thread::Builder::new().name("gpu probe limit".into()).spawn(move || {
        std::thread::sleep(limit);
        std::process::exit(4);
    });
    // A panic in wgpu is a failure, said as one.
    std::panic::set_hook(Box::new(move |info| {
        let mut out = std::io::stdout().lock();
        let message = info.to_string().split_whitespace().collect::<Vec<_>>().join(" ");
        let _ = writeln!(out, "{ANSWER} fail panic: {}", message.chars().take(512).collect::<String>());
        let _ = out.flush();
    }));
    match std::env::var(FAKE_ENV).ok().as_deref() {
        Some("crash") => std::process::abort(),
        Some("hang") => loop {
            std::thread::sleep(Duration::from_secs(60));
        },
        Some("fail") => {
            say("fail no adapter (fake)".into());
            std::process::exit(2);
        }
        Some("pass") => {
            say("ok fake adapter".into());
            std::process::exit(0);
        }
        Some("pass-gl") => {
            say("ok Gl fake adapter".into());
            std::process::exit(0);
        }
        _ => {}
    }
    let backend = args.first().map(String::as_str).filter(|b| !b.trim().is_empty());
    let tested = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw_or_auto_finish(|| options(backend)))) {
        // Automatic on Windows found no GPU on Direct3D 12, only WARP: OpenGL's GPU, if it draws,
        // else WARP as before. A panic in this try is not the test's failure. WARP chosen in
        // Preferences is kept.
        Ok(Ok((warp, device, _))) if opengl_after_d3d12(cfg!(target_os = "windows"), backend, device, is_named(&warp, adapter)) => {
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(|_| {}));
            let opengl = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw_or_auto_finish(|| options(Some(OPENGL)))));
            std::panic::set_hook(hook);
            match opengl {
                Ok(Ok((gpu, device, auto_finish))) if device != eframe::wgpu::DeviceType::Cpu => Ok(Ok((gpu, device, auto_finish))),
                _ => Ok(Ok((warp, device, false))),
            }
        }
        // The 32-bit program: Direct3D 12 refuses its pipelines, so OpenGL is all there is.
        Ok(Err(Failure::Driver(why))) if opengl_after_failure(crate::startup::PROGRAM_32_BIT, backend) => {
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(|_| {}));
            let opengl = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw_or_auto_finish(|| options(Some(OPENGL)))));
            std::panic::set_hook(hook);
            match opengl {
                Ok(Ok(passed)) => Ok(Ok(passed)),
                _ => Ok(Err(Failure::Driver(why))),
            }
        }
        tested => tested,
    };
    match tested {
        Ok(Ok((adapter, _, true))) => {
            say(format!("ok-auto-finish {adapter}"));
            std::process::exit(0);
        }
        Ok(Ok((adapter, _, false))) => {
            say(format!("ok {adapter}"));
            std::process::exit(0);
        }
        Ok(Err(Failure::Unavailable(why))) => {
            say(format!("unavailable {}", one_line(&why)));
            std::process::exit(2);
        }
        Ok(Err(Failure::Driver(why) | Failure::GlFenceTimeout(why))) => {
            say(format!("fail {}", one_line(&why)));
            std::process::exit(2);
        }
        // The hook said why.
        Err(_) => std::process::exit(3),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(512).collect()
}

/// Why the child's test did not pass.
enum Failure {
    /// No adapter or device for the API: the window would get none either, and the app already
    /// handles that (`no_window` starts once more on the software renderer). Not kept.
    Unavailable(String),
    /// The driver made a device and then failed with it.
    Driver(String),
    /// OpenGL's `glClientWaitSync` timed out on `Normal` fences while waiting for readback.
    /// Older Windows drivers (such as Intel HD Graphics 4000 `10.18.10.4252`) leave `GLsync`
    /// unsignaled even though rendering and `glMapBufferRange` complete normally.
    GlFenceTimeout(String),
}

enum RenderError {
    Timeout(String),
    Other(String),
}

/// Runs [`draw`]; if an OpenGL driver times out waiting on `Normal` fences and the user did not
/// explicitly configure `WGPU_GL_FENCE_BEHAVIOR`, retries once with `GlFenceBehavior::AutoFinish`.
/// Returns `(adapter_summary, device_type, needs_auto_finish)`.
fn draw_or_auto_finish(make_config: impl Fn() -> eframe::egui_wgpu::WgpuConfiguration) -> Result<(String, eframe::wgpu::DeviceType, bool), Failure> {
    let config = make_config();
    let env_set = eframe::wgpu::GlFenceBehavior::from_env().is_some();
    let already_auto_finish = match &config.wgpu_setup {
        eframe::egui_wgpu::WgpuSetup::CreateNew(setup) => setup.instance_descriptor.backend_options.gl.fence_behavior.is_auto_finish(),
        _ => false,
    };
    match draw(&config) {
        Ok((summary, device)) => Ok((summary, device, false)),
        Err(Failure::GlFenceTimeout(why)) if !already_auto_finish && !env_set => {
            let mut retry = make_config();
            apply_gl_auto_finish(&mut retry);
            match draw(&retry) {
                Ok((summary, device)) => Ok((summary, device, true)),
                Err(Failure::Driver(err) | Failure::GlFenceTimeout(err)) => Err(Failure::Driver(err)),
                Err(Failure::Unavailable(_)) => Err(Failure::Driver(why)),
            }
        }
        Err(other) => Err(other),
    }
}

/// Make the device `config` describes, as eframe makes the window's (without a surface), draw a
/// triangle over a small target and read it back.
fn draw(config: &eframe::egui_wgpu::WgpuConfiguration) -> Result<(String, eframe::wgpu::DeviceType), Failure> {
    use eframe::wgpu;
    let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &config.wgpu_setup else { return Err(Failure::Unavailable("no device to create".into())) };
    let instance = pollster::block_on(config.wgpu_setup.new_instance());
    let adapters = pollster::block_on(instance.enumerate_adapters(setup.instance_descriptor.backends));
    let adapter = match &setup.native_adapter_selector {
        Some(select) => select(&adapters, None).map_err(Failure::Unavailable)?,
        None => pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: setup.power_preference,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| Failure::Unavailable(format!("no adapter: {e}")))?,
    };
    let info = adapter.get_info();
    let summary = adapter_summary(&info);
    let (device, queue) = pollster::block_on(adapter.request_device(&(setup.device_descriptor)(&adapter)))
        .map_err(|e| Failure::Unavailable(format!("no device on {summary}: {e}")))?;
    let lost = solidcraft_viewport_gpu::DeviceLost::watch(&device);
    let (pixel, error) = solidcraft_viewport_gpu::capture_errors(&device, || render(&device, &queue));
    if let Some(error) = error {
        return Err(Failure::Driver(format!("{summary}: {error}")));
    }
    if lost.is_lost() {
        return Err(Failure::Driver(format!("{summary}: device lost ({})", lost.reason().unwrap_or_default())));
    }
    let pixel = pixel.map_err(|e| match e {
        RenderError::Timeout(msg) if info.backend == wgpu::Backend::Gl => Failure::GlFenceTimeout(format!("{summary}: {msg}")),
        RenderError::Timeout(msg) | RenderError::Other(msg) => Failure::Driver(format!("{summary}: {msg}")),
    })?;
    let close = pixel.iter().zip(PROBE_COLOUR).all(|(got, want)| got.abs_diff(want) <= 3);
    if !close {
        return Err(Failure::Driver(format!("{summary}: drew {pixel:?}, not {PROBE_COLOUR:?}")));
    }
    Ok((summary, info.device_type))
}

fn render(device: &eframe::wgpu::Device, queue: &eframe::wgpu::Queue) -> Result<[u8; 4], RenderError> {
    use eframe::wgpu;
    const SHADER: &str = "
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 1.0);
}";
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let module =
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("gpu probe"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("gpu probe"),
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gpu probe"),
        size: wgpu::Extent3d { width: PROBE_SIZE, height: PROBE_SIZE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    // Rows are padded to wgpu's copy alignment.
    let row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT.max(PROBE_SIZE * 4);
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("gpu probe read"),
        size: u64::from(row * PROBE_SIZE),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gpu probe"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(PROBE_SIZE) },
        },
        wgpu::Extent3d { width: PROBE_SIZE, height: PROBE_SIZE, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| match e {
        wgpu::PollError::Timeout => RenderError::Timeout(format!("waiting for the picture: {e}")),
        other => RenderError::Other(format!("waiting for the picture: {other}")),
    })?;
    let bytes = slice.get_mapped_range().map_err(|e| RenderError::Other(format!("reading the picture back: {e}")))?;
    let middle = (PROBE_SIZE / 2 * row + PROBE_SIZE / 2 * 4) as usize;
    bytes
        .get(middle..middle + 4)
        .and_then(|p| <[u8; 4]>::try_from(p).ok())
        .ok_or_else(|| RenderError::Other("the picture read back short".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(key: &str) -> Record {
        Record { key: key.into(), passed: true, detail: "Vulkan card".into(), hung: false, gl_auto_finish: false }
    }

    #[test]
    fn a_kept_pass_for_this_version_and_these_drivers_skips_the_test() {
        let (choice, keep) = decide(Mode::Auto, Some(&passed("k")), "k", false, unreachable_run);
        assert!(!choice.software && choice.confirm.is_some() && choice.waited.is_zero());
        assert_eq!(keep, None, "the kept result stays");
    }

    fn unreachable_run() -> Outcome {
        Outcome::Unavailable("the test must not run".into())
    }

    #[test]
    fn a_kept_failure_starts_on_software_without_testing_again() {
        let kept = Record { key: "k".into(), passed: false, detail: "crashed".into(), hung: false, gl_auto_finish: false };
        let ran = std::cell::Cell::new(false);
        let (choice, keep) = decide(Mode::Auto, Some(&kept), "k", false, || {
            ran.set(true);
            Outcome::Passed("x".into())
        });
        assert!(!ran.get() && choice.software && choice.why.as_deref() == Some("crashed") && keep.is_none());
    }

    #[test]
    fn an_update_a_driver_change_a_failed_launch_or_always_test_again() {
        for (key, previous_failed, mode) in [("new version", false, Mode::Auto), ("k", true, Mode::Auto), ("k", false, Mode::Always)] {
            let ran = std::cell::Cell::new(false);
            let (choice, keep) = decide(mode, Some(&passed("k")), key, previous_failed, || {
                ran.set(true);
                Outcome::Failed("hung".into())
            });
            assert!(ran.get(), "{key} {previous_failed} {mode:?}");
            assert!(choice.software);
            assert_eq!(keep, Some(Some(Record { key: key.into(), passed: false, detail: "hung".into(), hung: false, gl_auto_finish: false })));
        }
    }

    /// A slow machine is not a broken driver: one hang starts on software and tests again next
    /// launch; a second hang in a row is kept.
    #[test]
    fn one_hang_tests_again_next_launch_and_two_are_kept() {
        let (choice, keep) = decide(Mode::Auto, None, "k", false, || Outcome::Hung("slow".into()));
        assert!(choice.software);
        let Some(Some(first)) = keep else { panic!("{keep:?}") };
        assert!(first.hung && !first.passed);
        let ran = std::cell::Cell::new(false);
        let (choice, keep) = decide(Mode::Auto, Some(&first), "k", false, || {
            ran.set(true);
            Outcome::Hung("slow".into())
        });
        assert!(ran.get() && choice.software);
        let Some(Some(second)) = keep else { panic!("{keep:?}") };
        assert!(!second.hung && !second.passed, "kept as a failure");
        let (choice, _) = decide(Mode::Auto, Some(&second), "k", false, unreachable_run);
        assert!(choice.software);
        let (choice, keep) = decide(Mode::Auto, Some(&first), "k", false, || Outcome::Passed("card".into()));
        assert!(!choice.software && keep.is_some_and(|k| k.is_some_and(|r| r.passed)));
        // A test that could not run after one hang forgets the hang: two must come in a row.
        let (choice, keep) = decide(Mode::Auto, Some(&first), "k", false, || Outcome::Unavailable("no adapter".into()));
        assert!(!choice.software);
        assert_eq!(keep, Some(None));
    }

    /// A fake adapter as one backend reports it: what wgpu-hal 30's Direct3D 12 backend reads
    /// before it offers an adapter at all (`dx12/adapter.rs`: resource binding tier 2 or higher,
    /// and shader model 6.0 or higher), and the summary the test prints.
    struct Fake {
        backend: eframe::wgpu::Backend,
        name: &'static str,
        device: eframe::wgpu::DeviceType,
        binding_tier: u8,
        shader_model: (u8, u8),
    }

    impl Fake {
        fn offered(&self) -> bool {
            self.backend != eframe::wgpu::Backend::Dx12 || (self.binding_tier >= 2 && self.shader_model >= (6, 0))
        }

        fn summary(&self) -> String {
            format!("{:?} {} [8086:1616] {:?} driver x", self.backend, self.name, self.device)
        }
    }

    /// wgpu's high-performance pick among the adapters a backend offers: a discrete GPU, then an
    /// integrated one, then a virtual one, then software (as `startup::best_adapter`).
    fn pick(adapters: &[Fake]) -> Option<&Fake> {
        use eframe::wgpu::DeviceType;
        let rank = |t: DeviceType| match t {
            DeviceType::DiscreteGpu => 0,
            DeviceType::IntegratedGpu => 1,
            DeviceType::VirtualGpu => 2,
            DeviceType::Cpu => 3,
            DeviceType::Other => 4,
        };
        adapters.iter().filter(|a| a.offered()).min_by_key(|a| rank(a.device))
    }

    /// The window's adapter and API for Automatic on Windows, as the test and `main` decide them:
    /// Direct3D 12's pick (the card named in Preferences, `adapter`, when Direct3D 12 offers it),
    /// then OpenGL's only when that is software and not the named card. Returns the adapters
    /// tried in order and the API the window starts (`None`: as chosen, Direct3D 12 alone).
    fn launch_named(backend: Option<&str>, adapter: Option<&str>, d3d12: &[Fake], opengl: &[Fake]) -> (Vec<String>, Option<&'static str>) {
        let named = d3d12.iter().find(|a| a.offered() && adapter.is_some_and(|n| solidcraft_ui_egui::prefs::same_graphics_card(n, a.name)));
        let first = named.or_else(|| pick(d3d12)).expect("WARP is always there");
        let mut tried = vec![first.summary()];
        let mut passed = first.summary();
        if opengl_after_d3d12(true, backend, first.device, is_named(&first.summary(), adapter)) {
            match pick(opengl) {
                Some(gpu) if gpu.device != eframe::wgpu::DeviceType::Cpu => {
                    tried.push(gpu.summary());
                    passed = gpu.summary();
                }
                other => tried.extend(other.map(Fake::summary).or(Some("OpenGL: no GPU".into()))),
            }
        }
        (tried, window_api(true, backend, Some(&passed)))
    }

    fn launch(backend: Option<&str>, d3d12: &[Fake], opengl: &[Fake]) -> (Vec<String>, Option<&'static str>) {
        launch_named(backend, None, d3d12, opengl)
    }

    fn warp() -> Fake {
        use eframe::wgpu::{Backend, DeviceType};
        Fake { backend: Backend::Dx12, name: "Microsoft Basic Render Driver", device: DeviceType::Cpu, binding_tier: 3, shader_model: (6, 5) }
    }

    /// #25570: an Intel HD Graphics 5500 (Broadwell: Direct3D 12 feature level 11_1, resource
    /// binding tier 1, shader model 5.1) is not offered by wgpu's Direct3D 12 backend, so
    /// Automatic on Windows found only WARP. The test then takes its OpenGL GPU, as 0.51.2 did.
    /// A machine whose GPU Direct3D 12 offers takes exactly the path it took before: one adapter
    /// tried, and the window's API and backends unchanged.
    #[test]
    fn automatic_on_windows_tries_opengl_only_when_direct3d_12_has_no_gpu() {
        use crate::startup::window_backends;
        use eframe::wgpu::{Backend, Backends, DeviceType};
        let hd5500 =
            |backend| Fake { backend, name: "Intel(R) HD Graphics 5500", device: DeviceType::IntegratedGpu, binding_tier: 1, shader_model: (5, 1) };
        let (tried, api) = launch(None, &[hd5500(Backend::Dx12), warp()], &[hd5500(Backend::Gl)]);
        assert_eq!(tried, [warp().summary(), hd5500(Backend::Gl).summary()]);
        assert_eq!(api, Some("gl"));
        assert_eq!(window_backends(true, false, false, api), Some(Backends::GL));

        // No GPU on OpenGL either (a CI runner, a GPU-less VM): WARP as before.
        let (tried, api) = launch(None, &[warp()], &[]);
        assert_eq!(tried, [warp().summary(), "OpenGL: no GPU".to_string()]);
        assert_eq!(api, None);

        // Every GPU Direct3D 12 offers: exactly today's order, one adapter, no OpenGL.
        let iris = |device| Fake { backend: Backend::Dx12, name: "Intel(R) Iris(R) Xe Graphics", device, binding_tier: 3, shader_model: (6, 6) };
        for automatic in [None, Some(""), Some("auto"), Some(" Auto ")] {
            for device in [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu, DeviceType::VirtualGpu] {
                let (tried, api) = launch(automatic, &[iris(device), warp()], &[hd5500(Backend::Gl)]);
                assert_eq!(tried, [iris(device).summary()], "{automatic:?} {device:?}");
                assert_eq!(api, None);
                assert_eq!(window_backends(true, false, false, api.or(automatic)), Some(Backends::DX12));
            }
        }
    }

    /// WARP chosen in Preferences › Graphics with the API on Automatic, on a machine whose GPU
    /// Direct3D 12 offers: the window starts on WARP under Direct3D 12, as chosen, not on OpenGL's
    /// GPU (which has no WARP, so the list then called the choice unavailable). A GPU named under
    /// OpenGL that Direct3D 12 does not offer (#25570's HD Graphics 5500) still takes the OpenGL
    /// step, and so does an empty name or one of another card.
    #[test]
    fn warp_chosen_in_preferences_stays_on_direct3d_12() {
        use eframe::wgpu::{Backend, DeviceType};
        let rtx = |backend, name| Fake { backend, name, device: DeviceType::DiscreteGpu, binding_tier: 3, shader_model: (6, 7) };
        let d3d12 = [rtx(Backend::Dx12, "NVIDIA GeForce RTX 3080"), warp()];
        let opengl = [rtx(Backend::Gl, "NVIDIA GeForce RTX 3080/PCIe/SSE2")];
        for chosen in ["Microsoft Basic Render Driver", "microsoft basic render driver", " Microsoft Basic Render Driver "] {
            let (tried, api) = launch_named(None, Some(chosen), &d3d12, &opengl);
            assert_eq!(tried, [warp().summary()], "{chosen}");
            assert_eq!(api, None, "{chosen}");
        }
        // Nothing named, or the GPU named: Direct3D 12's GPU, as before.
        for chosen in [None, Some(""), Some("NVIDIA GeForce RTX 3080/PCIe/SSE2")] {
            let (tried, api) = launch_named(None, chosen, &d3d12, &opengl);
            assert_eq!(tried, [d3d12[0].summary()], "{chosen:?}");
            assert_eq!(api, None, "{chosen:?}");
        }
        // #25570: the HD 5500 named (under OpenGL) is not offered by Direct3D 12, whose pick is
        // WARP, not the named card: OpenGL's GPU, as before.
        let hd5500 =
            |backend| Fake { backend, name: "Intel(R) HD Graphics 5500", device: DeviceType::IntegratedGpu, binding_tier: 1, shader_model: (5, 1) };
        let (tried, api) = launch_named(None, Some("Intel(R) HD Graphics 5500"), &[hd5500(Backend::Dx12), warp()], &[hd5500(Backend::Gl)]);
        assert_eq!(tried, [warp().summary(), hd5500(Backend::Gl).summary()]);
        assert_eq!(api, Some("gl"));

        // The name is read from the test's adapter line as start-up compares names.
        let line = "Dx12 Microsoft Basic Render Driver [1414:008c] Cpu driver x y";
        assert!(is_named(line, Some("Microsoft Basic Render Driver")));
        assert!(is_named(line, Some("MICROSOFT BASIC RENDER DRIVER")));
        assert!(!is_named(line, Some("Microsoft Basic")));
        assert!(!is_named(line, Some("NVIDIA GeForce RTX 3080")));
        assert!(!is_named(line, Some("  ")));
        assert!(!is_named(line, None));
        assert!(!is_named("", Some("Microsoft Basic Render Driver")));
    }

    /// #37249: in the 32-bit Windows program Direct3D 12 draws nothing, on a GPU or WARP.
    #[test]
    fn only_the_32_bit_program_tries_opengl_after_a_direct3d_12_failure() {
        for backend in [None, Some("auto"), Some("cpu")] {
            assert!(opengl_after_failure(true, backend), "{backend:?}");
            assert!(!opengl_after_failure(false, backend), "{backend:?}: the 64-bit app keeps the software renderer");
        }
        for chosen in ["dx12", "vulkan", "gl"] {
            assert!(!opengl_after_failure(true, Some(chosen)), "{chosen} was chosen");
        }
    }

    /// The 32-bit program's software launch: OpenGL when that drew, software as before when that
    /// did, and the reason when nothing did.
    #[test]
    fn the_software_launch_starts_on_what_drew() {
        let software = Start { software: true, tried_software: true, opengl: None, gl_auto_finish: false };
        let gl = "Gl Intel(R) HD Graphics 5500 [8086:1616] IntegratedGpu driver x".to_string();
        let on_gl = Start { software: false, opengl: Some(OPENGL), ..software };
        // The test draws without a window, so the window can still fail: that is reported, as
        // another software launch would come back here without end.
        assert!(on_gl.tried_software);
        assert_eq!(software.after_software_test(Outcome::Passed(gl.clone())), Ok(on_gl));
        assert_eq!(software.after_software_test(Outcome::PassedAutoFinish(gl)), Ok(Start { gl_auto_finish: true, ..on_gl }));
        assert_eq!(software.after_software_test(Outcome::Passed(warp().summary())), Ok(software));
        assert_eq!(software.after_software_test(Outcome::Unavailable("off".into())), Ok(software));
        assert_eq!(software.after_software_test(Outcome::Failed("refused".into())), Err("refused".into()));
    }

    /// A chosen API (or the software renderer), and macOS and Linux, never take the OpenGL step:
    /// the window starts what was chosen, whatever the test passed on.
    #[test]
    fn a_chosen_api_and_other_systems_never_switch_to_opengl() {
        use eframe::wgpu::DeviceType;
        let gl = "Gl Intel(R) HD Graphics 5500 [8086:1616] IntegratedGpu driver x";
        let on_gl = Some(gl);
        for chosen in ["dx12", "vulkan", "gl", "cpu", "DX12"] {
            assert!(!opengl_after_d3d12(true, Some(chosen), DeviceType::Cpu, false), "{chosen}");
            assert_eq!(window_api(true, Some(chosen), on_gl), None, "{chosen}");
        }
        assert!(!opengl_after_d3d12(false, None, DeviceType::Cpu, false));
        assert_eq!(window_api(false, None, on_gl), None);
        assert!(opengl_after_d3d12(true, None, DeviceType::Cpu, false));
        assert_eq!(window_api(true, None, Some("Dx12 Microsoft Basic Render Driver [1414:008c] Cpu driver x")), None);
        assert_eq!(window_api(true, None, None), None);
        // A kept pass on OpenGL is used without testing again; its adapter reaches `main`.
        let kept = Record { key: "k".into(), passed: true, detail: gl.into(), hung: false, gl_auto_finish: false };
        let (choice, _) = decide(Mode::Auto, Some(&kept), "k", false, unreachable_run);
        assert_eq!(window_api(true, None, choice.adapter.as_deref()), Some("gl"));
        let (choice, _) = decide(Mode::Auto, None, "k", false, || Outcome::Passed(gl.into()));
        assert_eq!(choice.adapter.as_deref(), on_gl);
    }

    #[test]
    fn off_never_tests_and_a_test_that_cannot_run_starts_as_before() {
        let (choice, keep) = decide(Mode::Off, None, "k", true, || Outcome::Failed("x".into()));
        assert_eq!((choice, keep), (Choice::default(), None));
        let (choice, keep) = decide(Mode::Auto, None, "k", false, || Outcome::Unavailable("no program".into()));
        assert!(!choice.software && choice.confirm.is_none() && keep.is_none());
        let (_, keep) = decide(Mode::Auto, Some(&passed("k")), "k", true, || Outcome::Unavailable("no program".into()));
        assert_eq!(keep, Some(None), "after a failed launch the old pass is forgotten");
    }

    #[test]
    fn turning_indirect_call_validation_off_changes_the_key() {
        let of = |vars: &[(&str, &str)]| {
            let environment = environment_from(vars.iter().map(|(n, v)| (n.to_string(), v.to_string())));
            key("0.52 abc", "f", None, &environment)
        };
        for name in ["WGPU_VALIDATION_INDIRECT_CALL", "WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER", "DRI_PRIME"] {
            assert_ne!(of(&[(name, "0")]), of(&[]), "{name}");
        }
        assert_eq!(of(&[("HOME", "/h")]), of(&[]), "other variables do not count");
    }

    #[test]
    fn modes_keys_records_and_timeouts_read_back() {
        assert_eq!(Mode::read(None), Mode::Auto);
        assert_eq!(Mode::read(Some(" OFF ")), Mode::Off);
        assert_eq!(Mode::read(Some("0")), Mode::Off);
        assert_eq!(Mode::read(Some("always")), Mode::Always);
        let a = key("0.52 abc", "f", None, &[("WGPU_BACKEND", None)]);
        let b = key("0.52 abc", "f", Some("vulkan"), &[("WGPU_BACKEND", None)]);
        let c = key("0.52 abc", "f", None, &[("WGPU_BACKEND", Some("gl".into()))]);
        assert!(a != b && a != c && b != c);
        let record = Record { key: a, passed: false, detail: "why".into(), hung: true, gl_auto_finish: false };
        assert_eq!(Record::parse(&record.to_json()), Some(record));
        let af = Record { key: "af".into(), passed: true, detail: "Gl Intel".into(), hung: false, gl_auto_finish: true };
        assert_eq!(Record::parse(&af.to_json()), Some(af));
        // Old records without `gl_auto_finish` default to false.
        assert_eq!(
            Record::parse(r#"{"key":"old","passed":true,"detail":"Gl card","hung":false}"#),
            Some(Record { key: "old".into(), passed: true, detail: "Gl card".into(), hung: false, gl_auto_finish: false })
        );
        assert_eq!(Record::parse("{\"key\":1}"), None);
        assert_eq!(Record::parse("not json"), None);
        assert_eq!(timeout(None), TIMEOUT);
        assert_eq!(timeout(Some("10")), Duration::from_millis(500));
        assert_eq!(timeout(Some("1500")), Duration::from_millis(1500));
        assert_eq!(timeout(Some("junk")), TIMEOUT);
        assert!(!drivers_fingerprint().is_empty());
        assert_eq!(drivers_fingerprint(), drivers_fingerprint(), "stable within a run");
    }

    /// A test that ran out of time names the time it had and how to give a slow driver longer,
    /// up to the most the variable takes (#29000).
    #[test]
    fn a_hung_test_says_how_to_give_the_driver_longer() {
        assert_eq!(
            hung_reason(TIMEOUT),
            "the graphics driver did not finish its start-up test in 6 s; a slow driver can be given longer with \
             SOLIDCRAFT_GPU_PROBE_TIMEOUT_MS=<milliseconds>, up to 60000"
        );
        assert!(hung_reason(Duration::from_millis(1500)).starts_with("the graphics driver did not finish its start-up test in 1.5 s;"));
        assert_eq!(timeout(Some("60000")), Duration::from_millis(MAX_TIMEOUT_MS));
        assert_eq!(timeout(Some("90000")), Duration::from_millis(60_000));
    }

    /// The fake child: this test binary run again with `FAKE_CHILD` set, as a test that acts
    /// like the probe (it passes, fails, crashes or hangs).
    const FAKE_CHILD: &str = "SOLIDCRAFT_GPU_PROBE_TEST_CHILD";

    #[test]
    fn fake_probe_child() {
        let Ok(what) = std::env::var(FAKE_CHILD) else { return };
        match what.as_str() {
            "pass" => println!("{ANSWER} ok Fake adapter"),
            "pass-auto-finish" => println!("{ANSWER} ok-auto-finish Gl Intel HD 4000"),
            "fail" => {
                println!("{ANSWER} fail no adapter");
                std::process::exit(2);
            }
            "crash" => std::process::abort(),
            "silent" => std::process::exit(0),
            // A driver's stray bytes before the answer.
            "noise" => {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(b"\xff\xfe driver noise\n");
                let _ = writeln!(out, "{ANSWER} ok Noisy adapter");
            }
            // It passed, then the driver crashed on the way out.
            "ok-then-crash" => {
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "{ANSWER} ok Exit-crashing adapter");
                let _ = out.flush();
                std::process::abort();
            }
            "unavailable" => {
                println!("{ANSWER} unavailable no adapter");
                std::process::exit(2);
            }
            _ => loop {
                std::thread::sleep(Duration::from_secs(60));
            },
        }
    }

    fn fake(what: &str) -> std::process::Command {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap_or_default());
        command.args(["--exact", "gpu_probe::tests::fake_probe_child", "--nocapture", "--test-threads=1"]).env(FAKE_CHILD, what);
        command
    }

    #[test]
    fn a_probe_that_crashes_hangs_or_fails_is_a_failure_and_one_that_draws_passes() {
        assert_eq!(run_child(fake("pass"), Duration::from_secs(30)), Outcome::Passed("Fake adapter".into()));
        assert_eq!(run_child(fake("pass-auto-finish"), Duration::from_secs(30)), Outcome::PassedAutoFinish("Gl Intel HD 4000".into()));
        let (choice, keep) = decide(Mode::Auto, None, "k", false, || Outcome::PassedAutoFinish("Gl Intel HD 4000".into()));
        assert!(!choice.software && choice.gl_auto_finish && choice.adapter.as_deref() == Some("Gl Intel HD 4000"));
        let Some(Some(kept)) = keep else { panic!("{keep:?}") };
        assert!(kept.passed && kept.gl_auto_finish);
        let (reused, _) = decide(Mode::Auto, Some(&kept), "k", false, unreachable_run);
        assert!(!reused.software && reused.gl_auto_finish);
        let failed = |outcome: Outcome, words: &str| match outcome {
            Outcome::Failed(why) => assert!(why.contains(words), "{why}"),
            other => panic!("{other:?}"),
        };
        failed(run_child(fake("fail"), Duration::from_secs(30)), "no adapter");
        assert_eq!(run_child(fake("noise"), Duration::from_secs(30)), Outcome::Passed("Noisy adapter".into()));
        assert_eq!(run_child(fake("ok-then-crash"), Duration::from_secs(30)), Outcome::Passed("Exit-crashing adapter".into()));
        assert_eq!(run_child(fake("unavailable"), Duration::from_secs(30)), Outcome::Unavailable("no adapter".into()));
        failed(run_child(fake("crash"), Duration::from_secs(30)), "crashed");
        // Exiting cleanly without saying it drew is no pass.
        failed(run_child(fake("silent"), Duration::from_secs(30)), "crashed");
        let outcome = run_child(fake("hang"), Duration::from_millis(1500));
        assert!(matches!(&outcome, Outcome::Hung(why) if why.contains("did not finish")), "{outcome:?}");
        let missing = std::process::Command::new("/nonexistent/solidcraft-probe");
        assert!(matches!(run_child(missing, Duration::from_secs(1)), Outcome::Unavailable(_)));
    }

    /// A crashing probe's failure, written to and read back from a settings folder, starts the
    /// next launch on software without testing; a failed launch forgets it.
    #[test]
    fn a_kept_crash_is_read_back_and_a_failed_launch_forgets_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-gpu-probe-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(RECORD);
        let key = key("v", "f", None, &[] as &[(&str, Option<String>)]);
        let (choice, keep) = decide(Mode::Auto, None, &key, false, || run_child(fake("crash"), Duration::from_secs(30)));
        assert!(choice.software);
        if let Some(Some(record)) = keep {
            std::fs::write(&path, record.to_json()).unwrap_or_default();
        }
        let kept = std::fs::read_to_string(&path).ok().and_then(|t| Record::parse(&t));
        let (choice, _) = decide(Mode::Auto, kept.as_ref(), &key, false, unreachable_run);
        assert!(choice.software && choice.why.is_some_and(|w| w.contains("crashed")));
        forget(Some(&dir));
        assert!(!path.exists(), "forgotten");
        forget(Some(&dir));
        let _ = std::fs::remove_dir(&dir);
    }
}
