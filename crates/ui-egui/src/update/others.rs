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
//! A server answering a call, and a command-line run (`solidcraft-cli run`, `exec`, ...), are at
//! work: they are not ended unless the user says so (Close them and update), since that would
//! stop what they are doing. A server says whether it is answering a call (solidcraft_io::at_work);
//! a program that says nothing is taken to be at work.
//!
//! The macOS Quick Look extensions in the app bundle (Finder's icons and Space previews) run from
//! the installation too, started by the system and kept for its next request. They hold nothing:
//! they are always ended, and the system starts them again when Finder next asks.
//!
//! Another SolidCraft *window* is never ended. On Windows the update asks it to close only when
//! the user says so (Close them and update), and it then asks about its unsaved designs as its
//! close button would. On macOS and Linux it is never signalled at all: a window answers SIGTERM
//! as the system's quit at log-out (apps/solidcraft/src/system_quit.rs), closing without asking
//! about unsaved designs, so the Update window names the windows and asks the user to close them,
//! and the update waits for that ([`ASKS_WINDOWS`]). If one stays open, the update says so.

use solidcraft_engine::geom::SliceSort as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use solidcraft_engine::io::at_work::Report;
use solidcraft_engine::io::processes::Process;

/// What another SolidCraft program from this installation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// An MCP server or other command-line run: no window, nobody's open designs.
    Background,
    /// The desktop app with its window.
    Window,
    /// A macOS Quick Look extension (Finder icons, Space previews): holds nothing.
    QuickLook,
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
    /// A background program at work: a server answering a call, a command-line run, or one that
    /// does not say. A launcher and the app it started are at work together.
    pub busy: bool,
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

/// Which of the programs SolidCraft installs a file is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Program {
    /// The app (`solidcraft`), with a window or as the CLI (`--cli`).
    App,
    /// The CLI launcher beside it (`solidcraft-cli`).
    Launcher,
    /// A Quick Look extension in the macOS app bundle.
    QuickLook,
}

/// The program file names SolidCraft installs.
fn our_program(exe: &Path) -> Option<Program> {
    // Either separator: a Windows path reads as one name on other systems (and in tests).
    let path = exe.to_string_lossy().to_ascii_lowercase();
    let name = path.rsplit(['/', '\\']).next()?;
    match name.strip_suffix(".exe").unwrap_or(name) {
        "solidcraft" => Some(Program::App),
        "solidcraft-cli" => Some(Program::Launcher),
        "solidcraft-thumbnail-extension" | "solidcraft-preview-extension" => Some(Program::QuickLook),
        _ => None,
    }
}

/// The other SolidCraft programs in `list` that run from `root`. `me` is this process: it, and
/// the processes it was started by (the copy that watches it for crashes), are not counted.
/// The crash-watch helper and the graphics test a window starts end with that window.
/// `reports` are the servers' own (solidcraft_io::at_work::read): which of them wait for a call.
pub fn find(list: &[Process], me: u32, root: &Path, reports: &[Report]) -> Vec<Other> {
    let by_pid = |pid: u32| list.iter().find(|p| p.pid == pid);
    let mut mine = vec![me];
    let mut at = by_pid(me).and_then(|p| p.parent);
    while let Some(pid) = at.filter(|pid| !mine.contains(pid) && mine.len() < 64) {
        mine.push(pid);
        at = by_pid(pid).and_then(|p| p.parent);
    }
    let launcher = |p: &Process| p.exe.as_deref().and_then(our_program) == Some(Program::Launcher);
    let role = |p: &Process| -> Option<Role> {
        let exe = p.exe.as_deref()?;
        let program = our_program(exe)?;
        if !super::same_or_inside(exe, root, true) {
            return None;
        }
        let first = p.args.get(1).map(|a| a.to_string_lossy());
        match first.as_deref() {
            _ if program == Program::QuickLook => Some(Role::QuickLook),
            Some("--crash-watch" | "--gpu-probe") => None,
            _ if program == Program::Launcher => Some(Role::Background),
            Some("--cli") => Some(Role::Background),
            _ => Some(Role::Window),
        }
    };
    // Waiting for its next call, by its own report; a program without one is at work.
    let waits = |p: &Process| reports.iter().any(|r| r.of(p) && r.idle());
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
                Role::QuickLook => true,
            };
            let started_by = (role == Role::Background && counted)
                .then(|| p.parent.and_then(by_pid).map(|parent| client_name(&parent.name)))
                .flatten()
                .filter(|n| !n.is_empty() && !SYSTEM_PARENTS.contains(&n.as_str()));
            // A launcher waits for the app it started (Windows), which is the one that reports.
            let app = found.iter().find(|(c, r)| *r == Role::Background && c.parent == Some(p.pid)).map(|(c, _)| *c);
            let busy = role == Role::Background && !waits(app.unwrap_or(p));
            Other { pid: p.pid, role, counted, launcher: launcher(p), started_by, busy }
        })
        .collect()
}

/// The system's own process, which takes over a program whose parent ended: no one people would
/// know as having started it.
const SYSTEM_PARENTS: [&str; 3] = ["systemd", "init", "launchd"];

/// A program's name as people know it: `Claude.exe` is Claude.
fn client_name(name: &str) -> String {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".exe") { name.get(..name.len() - 4).unwrap_or(name).to_string() } else { name.to_string() }
}

/// What the update does about the other programs it found.
pub struct Ending<'a> {
    /// Ask a server that reads as idle to stop if it still is (solidcraft_io::at_work::request_stop).
    pub stop: &'a dyn Fn(u32) -> bool,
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

/// Close `others`: the Quick Look extensions always (asked, then ended after [`BACKGROUND_GRACE`]);
/// the MCP servers that read as idle are asked to stop if they still are, and never ended: one
/// that has started a call or holds work since goes on, and is returned as at work. With `all`
/// (the user said so), the background programs at work are asked and ended like the extensions,
/// and the other windows are asked where [`ASKS_WINDOWS`], never ended, and waited for up to
/// [`WINDOW_GRACE`]. Returns the ones still running.
pub fn close(others: &[Other], all: bool, how: &Ending) -> Vec<Other> {
    close_asking(others, all, ASKS_WINDOWS, how)
}

/// [`close`], asking the windows only when `ask_windows` (the tests take both ways).
pub fn close_asking(others: &[Other], all: bool, ask_windows: bool, how: &Ending) -> Vec<Other> {
    let windows = all;
    // Idle servers decide themselves, at the moment they are asked (solidcraft_io::at_work).
    let stopping: Vec<&Other> = others.iter().filter(|o| o.role == Role::Background && !o.busy && !all).collect();
    for o in &stopping {
        (how.stop)(o.pid);
    }
    // A window is asked through the app itself, not the copy that watches it for crashes, which
    // ends after it.
    let asked: Vec<&Other> = others
        .iter()
        .filter(|o| match o.role {
            Role::Background => all,
            Role::QuickLook => true,
            Role::Window => windows && ask_windows && o.counted,
        })
        .collect();
    for o in &asked {
        // A launcher has nothing to ask: it ends with the app it started (and is ended with the
        // stragglers if it does not). An MCP server that can't be asked (on Windows, a CLI older
        // than cli_close) is ended at once.
        let launcher = cfg!(windows) && o.launcher;
        if !(launcher || (how.ask)(o.pid)) && o.role != Role::Window {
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
    let background: Vec<u32> = asked.iter().filter(|o| o.role != Role::Window).map(|o| o.pid).collect();
    let all_background: Vec<u32> = background.iter().copied().chain(stopping.iter().map(|o| o.pid)).collect();
    wait(&all_background, BACKGROUND_GRACE);
    // Only what the user agreed to, and what holds nothing, is ended after the grace.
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
    others
        .iter()
        .filter(|o| (how.running)(o.pid))
        .map(|o| {
            let mut o = o.clone();
            // An idle server that didn't stop had a call or work by then.
            if stopping.iter().any(|s| s.pid == o.pid) {
                o.busy = true;
            }
            o
        })
        .collect()
}

/// The system's own process calls.
pub fn system() -> Ending<'static> {
    Ending {
        stop: &solidcraft_engine::io::at_work::request_stop,
        ask: &solidcraft_engine::io::processes::ask_to_end,
        end: &solidcraft_engine::io::processes::end,
        running: &solidcraft_engine::io::processes::running,
        sleep: &std::thread::sleep,
    }
}

/// What quitting the last SolidCraft window ends ([`at_quit`]), and what it asks about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AtQuit {
    /// Ended without asking: the Quick Look extensions, and the MCP servers waiting for a call
    /// when an update waits.
    pub end: Vec<Other>,
    /// At work when an update waits: ended only if the user says so.
    pub ask: Vec<Other>,
}

/// What quitting does about the other programs `found` from this installation, so that an update
/// (SolidCraft's own, or a launcher's) can replace it: the Quick Look extensions are ended; when
/// `update_waits` (a newer version is known, or one is ready to install), so are the MCP servers
/// waiting for a call, and the programs at work are asked about. Without an update they are left
/// to the AI apps that use them. None while another SolidCraft window runs from here: it still
/// uses the installation, and quitting this one leaves everything as it is.
pub fn at_quit(found: &[Other], update_waits: bool) -> Option<AtQuit> {
    if found.iter().any(|o| o.role == Role::Window) {
        return None;
    }
    let (end, ask) =
        found.iter().filter(|o| o.role == Role::QuickLook || (update_waits && o.role == Role::Background)).cloned().partition(|o| !o.busy);
    Some(AtQuit { end, ask })
}

/// What still runs, for the Update window: "2 MCP servers (started by Claude, Cursor), 1 SolidCraft
/// program at work, 1 SolidCraft window".
pub fn describe(others: &[Other]) -> String {
    let counted = |role: Role| others.iter().filter(move |o| o.counted && o.role == role);
    let windows = counted(Role::Window).count();
    let quick_look = counted(Role::QuickLook).count();
    let mut parts = Vec::new();
    for busy in [false, true] {
        let group: Vec<&Other> = counted(Role::Background).filter(|o| o.busy == busy).collect();
        let n = group.len();
        if n == 0 {
            continue;
        }
        let mut clients: Vec<&str> = group.iter().filter_map(|o| o.started_by.as_deref()).collect();
        clients.sort_erased();
        clients.dedup();
        let text = match (busy, n) {
            (false, 1) => tr!("update.running_servers_one").to_string(),
            (false, _) => tr!("update.running_servers", count = &n.to_string()),
            (true, 1) => tr!("update.running_busy_one").to_string(),
            (true, _) => tr!("update.running_busy", count = &n.to_string()),
        };
        parts.push(if clients.is_empty() { text } else { tr!("update.running_started_by", what = &text, clients = &clients.join(", ")) });
    }
    if quick_look > 0 {
        parts.push(if quick_look == 1 {
            tr!("update.running_quick_look_one").to_string()
        } else {
            tr!("update.running_quick_look", count = &quick_look.to_string())
        });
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
