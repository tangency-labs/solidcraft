//! The other SolidCraft programs running from this installation, which an update must not find
//! there (#33082, #30745, #22835).
//!
//! AI apps (Claude, Cursor, Codex, …) start SolidCraft's MCP server, `solidcraft-cli mcp`, and keep
//! it running for as long as they are open, often one per session. It runs the app's own program
//! (`solidcraft --cli`, started by the `solidcraft-cli` launcher), so after the window is closed
//! the installation is still in use: the Windows installer cannot replace its files and ends with
//! 1603 (it then starts the old version again), and macOS cannot replace the app bundle.
//!
//! So before the update hands over to the installer or the disk image, it looks for those
//! programs ([`find`]) and closes them ([`close`]): first asking (SIGTERM; on Windows a close
//! request, which the CLI answers by ending, apps/solidcraft/src/cli_close.rs), then ending the
//! ones that did not. That is safe: an MCP server shows nothing and keeps no one's designs open
//! in a window, and AI apps start it again when they next need it (on the new version).
//!
//! Another SolidCraft *window* is never ended. On Windows the update asks it to close only when
//! the user says so (Close them and update), and it then asks about its unsaved designs as its
//! close button would. On macOS and Linux it is never signalled at all: a window answers SIGTERM
//! as the system's quit at log-out (apps/solidcraft/src/system_quit.rs), closing without asking
//! about unsaved designs, so the Update window names the windows and asks the user to close them,
//! and the update waits for that ([`ASKS_WINDOWS`]). If one stays open, the update says so.

use std::path::{Path, PathBuf};
use std::time::Duration;

use solidcraft_engine::io::processes::Process;

/// What another SolidCraft program from this installation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// An MCP server or other command-line run: no window, nobody's open designs.
    Background,
    /// The desktop app with its window.
    Window,
}

/// Another SolidCraft program from this installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Other {
    pub pid: u32,
    pub role: Role,
    /// Counted once in what is shown: an MCP server is a launcher and the app it started, and a
    /// window on Windows and Linux is the app and the copy that watches it for crashes.
    pub counted: bool,
    /// A `solidcraft-cli` program: on Windows the package's launcher, which waits for the app it
    /// started (elsewhere the launcher replaces itself with the app, so one running is a CLI).
    pub launcher: bool,
    /// The program outside SolidCraft that started it (`Claude`, `Cursor`), for an MCP server.
    pub started_by: Option<String>,
}

/// The installation an update replaces, for the installers that cannot replace a file in use:
/// the folder of a Windows `.msi` install, a macOS `.app` bundle. None for the others: an
/// AppImage, the portable folder and the standalone `.exe` are replaced by renaming, which works
/// while programs run from them.
pub fn installation(method: &super::install::Method, exe: &Path) -> Option<PathBuf> {
    match method {
        super::install::Method::Msi { .. } => exe.parent().map(Path::to_path_buf),
        super::install::Method::Dmg => super::app_bundle(exe),
        _ => None,
    }
}

/// The program file names SolidCraft installs: the app and the CLI launcher beside it.
fn our_program(exe: &Path) -> Option<bool> {
    // Either separator: a Windows path reads as one name on other systems (and in tests).
    let path = exe.to_string_lossy().to_ascii_lowercase();
    let name = path.rsplit(['/', '\\']).next()?;
    match name.strip_suffix(".exe").unwrap_or(name) {
        "solidcraft" => Some(false),
        "solidcraft-cli" => Some(true),
        _ => None,
    }
}

/// The other SolidCraft programs in `list` that run from `root`. `me` is this process: it, and
/// the processes it was started by (the copy that watches it for crashes), are not counted.
/// The crash-watch helper and the graphics test a window starts end with that window.
pub fn find(list: &[Process], me: u32, root: &Path) -> Vec<Other> {
    let by_pid = |pid: u32| list.iter().find(|p| p.pid == pid);
    let mut mine = vec![me];
    let mut at = by_pid(me).and_then(|p| p.parent);
    while let Some(pid) = at.filter(|pid| !mine.contains(pid) && mine.len() < 64) {
        mine.push(pid);
        at = by_pid(pid).and_then(|p| p.parent);
    }
    let launcher = |p: &Process| p.exe.as_deref().and_then(our_program) == Some(true);
    let role = |p: &Process| -> Option<Role> {
        let exe = p.exe.as_deref()?;
        let launcher = our_program(exe)?;
        if !super::same_or_inside(exe, root, true) {
            return None;
        }
        let first = p.args.get(1).map(|a| a.to_string_lossy());
        match first.as_deref() {
            Some("--crash-watch" | "--gpu-probe") => None,
            _ if launcher => Some(Role::Background),
            Some("--cli") => Some(Role::Background),
            _ => Some(Role::Window),
        }
    };
    let found: Vec<(&Process, Role)> = list.iter().filter(|p| !mine.contains(&p.pid)).filter_map(|p| Some((p, role(p)?))).collect();
    let role_of = |pid: Option<u32>| pid.and_then(|pid| found.iter().find(|(p, _)| p.pid == pid).map(|(_, r)| *r));
    found
        .iter()
        .map(|&(p, role)| {
            let counted = match role {
                // The app a launcher started is the same server as the launcher.
                Role::Background => role_of(p.parent) != Some(Role::Background),
                // The window, not the copy that watches it (its parent).
                Role::Window => !found.iter().any(|(c, r)| *r == Role::Window && c.parent == Some(p.pid)),
            };
            let started_by = (role == Role::Background && counted)
                .then(|| p.parent.and_then(by_pid).map(|parent| client_name(&parent.name)))
                .flatten()
                .filter(|n| !n.is_empty());
            Other { pid: p.pid, role, counted, launcher: launcher(p), started_by }
        })
        .collect()
}

/// A program's name as people know it: `Claude.exe` is Claude.
fn client_name(name: &str) -> String {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".exe") { name.get(..name.len() - 4).unwrap_or(name).to_string() } else { name.to_string() }
}

/// What the update does about the other programs it found.
pub struct Ending<'a> {
    pub ask: &'a dyn Fn(u32) -> bool,
    pub end: &'a dyn Fn(u32) -> bool,
    pub running: &'a dyn Fn(u32) -> bool,
    pub sleep: &'a dyn Fn(Duration),
}

/// How long MCP servers get to end after being asked, before they are ended.
pub const BACKGROUND_GRACE: Duration = Duration::from_secs(3);
/// How long other windows get, once the user has asked them to close: they may ask about
/// unsaved designs first.
pub const WINDOW_GRACE: Duration = Duration::from_secs(60);

/// Whether the update asks another SolidCraft window to close. On Windows the request is the
/// close button's (`taskkill` without `/F`), which asks about unsaved designs. On Unix the only
/// request is SIGTERM, which a window takes as the system quitting and closes without asking:
/// there the user closes the windows, and the update only waits for them.
pub const ASKS_WINDOWS: bool = !cfg!(unix);

/// Close `others`: the MCP servers always (asked, then ended after [`BACKGROUND_GRACE`]); with
/// `windows`, the other windows too: asked where [`ASKS_WINDOWS`], never ended, and waited for up
/// to [`WINDOW_GRACE`]. Returns the ones still running.
pub fn close(others: &[Other], windows: bool, how: &Ending) -> Vec<Other> {
    close_asking(others, windows, ASKS_WINDOWS, how)
}

/// [`close`], asking the windows only when `ask_windows` (the tests take both ways).
pub fn close_asking(others: &[Other], windows: bool, ask_windows: bool, how: &Ending) -> Vec<Other> {
    // A window is asked through the app itself, not the copy that watches it for crashes, which
    // ends after it.
    let asked: Vec<&Other> =
        others.iter().filter(|o| o.role == Role::Background || (windows && ask_windows && o.role == Role::Window && o.counted)).collect();
    for o in &asked {
        // A launcher has nothing to ask: it ends with the app it started (and is ended with the
        // stragglers if it does not). An MCP server that can't be asked (on Windows, a CLI older
        // than cli_close) is ended at once.
        let launcher = cfg!(windows) && o.launcher;
        if !(launcher || (how.ask)(o.pid)) && o.role == Role::Background {
            (how.end)(o.pid);
        }
    }
    // Time is counted in the waits taken, so a test's clock can run without waiting.
    let wait = |pids: &[u32], grace: Duration| {
        let step = Duration::from_millis(100);
        let mut waited = Duration::ZERO;
        while pids.iter().any(|&pid| (how.running)(pid)) && waited < grace {
            (how.sleep)(step);
            waited += step;
        }
    };
    let background: Vec<u32> = asked.iter().filter(|o| o.role == Role::Background).map(|o| o.pid).collect();
    wait(&background, BACKGROUND_GRACE);
    let mut stuck = 0;
    for &pid in &background {
        if (how.running)(pid) {
            (how.end)(pid);
            stuck += 1;
        }
    }
    if stuck > 0 {
        wait(&background, Duration::from_secs(2));
    }
    if windows {
        // Asked or not, the windows get the same time to close: the user may be closing them.
        let open: Vec<u32> = others.iter().filter(|o| o.role == Role::Window && o.counted).map(|o| o.pid).collect();
        wait(&open, WINDOW_GRACE);
    }
    others.iter().filter(|o| (how.running)(o.pid)).cloned().collect()
}

/// The system's own process calls.
pub fn system() -> Ending<'static> {
    Ending {
        ask: &solidcraft_engine::io::processes::ask_to_end,
        end: &solidcraft_engine::io::processes::end,
        running: &solidcraft_engine::io::processes::running,
        sleep: &std::thread::sleep,
    }
}

/// What still runs, for the Update window: "2 MCP servers (Claude, Cursor), 1 SolidCraft window".
pub fn describe(others: &[Other]) -> String {
    let counted = |role: Role| others.iter().filter(move |o| o.counted && o.role == role);
    let servers = counted(Role::Background).count();
    let windows = counted(Role::Window).count();
    let mut clients: Vec<&str> = counted(Role::Background).filter_map(|o| o.started_by.as_deref()).collect();
    clients.sort_unstable();
    clients.dedup();
    let mut parts = Vec::new();
    if servers > 0 {
        let text =
            if servers == 1 { tr!("update.running_servers_one").to_string() } else { tr!("update.running_servers", count = &servers.to_string()) };
        parts.push(if clients.is_empty() { text } else { tr!("update.running_started_by", what = &text, clients = &clients.join(", ")) });
    }
    if windows > 0 {
        parts.push(if windows == 1 {
            tr!("update.running_windows_one").to_string()
        } else {
            tr!("update.running_windows", count = &windows.to_string())
        });
    }
    parts.join(", ")
}
