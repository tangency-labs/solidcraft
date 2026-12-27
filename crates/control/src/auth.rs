//! The control channel's per-launch token (docs/control-protocol.md). An app listening for
//! control makes a random token, writes it to a file only the user can read
//! ([`App::token_path`]) and refuses every connection whose first request doesn't carry it, so
//! other users on the same machine (loopback is shared, on Windows across remote-desktop sessions
//! too) can't drive the app. Clients find it with [`App::client_token`]. Next to it, `<port>.pid`
//! names the process that wrote it, so a client refused with a leftover token can say the file is
//! stale.

use std::ffi::OsString;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Shortest token accepted from the app's `CONTROL_TOKEN` variable (hex characters).
pub const MIN_TOKEN_LEN: usize = 32;

/// Ports tried from the app's default port upward when it is taken (a second window, another
/// program).
pub const PORT_TRIES: u16 = 16;

/// The error a connection past the server's `MAX_CONNECTIONS` is refused with, unrun; here, not in
/// the desktop-only server, because clients on every target read it (docs/control-protocol.md).
pub const TOO_MANY_CONNECTIONS: &str = "too many connections";

/// Which app a control channel belongs to: where its token files live, its environment and its
/// name in messages.
#[derive(Clone, Copy)]
pub struct App {
    /// The app's name in messages ("restart SolidCraft").
    pub name: &'static str,
    /// The per-user data folder; the token files go in its `control` folder.
    pub data_dir: fn() -> Option<PathBuf>,
    /// The app's environment variable `name` (`CONTROL_DIR`, `CONTROL_TOKEN`), with the app's prefix.
    pub env: fn(&str) -> Option<OsString>,
    /// A time in seconds since the Unix epoch, as the app writes UTC times in messages.
    pub utc: fn(u64) -> String,
    /// The port the control channel tries first when the launch gives none. Below the ephemeral
    /// ranges of Linux (32768+) and Windows/macOS (49152+), so the system never hands it to an
    /// outgoing connection.
    pub default_port: u16,
}

/// Where the control channel listens, from the launch's `--control`/environment port and the app's
/// allow-agents setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listen {
    /// Exactly this port (`--control PORT`, the app's `CONTROL_PORT`); no fallback.
    Exact(u16),
    /// The app's [`App::default_port`], or the next free one of [`PORT_TRIES`].
    Default,
}

/// What a launch listens on. An explicit port wins over the app's allow-agents setting
/// (`enabled`), so a scripted launch works with the setting off; with the setting off and no port,
/// nothing listens.
pub fn plan(explicit: Option<u16>, enabled: bool) -> Option<Listen> {
    match explicit {
        Some(port) => Some(Listen::Exact(port)),
        None if enabled => Some(Listen::Default),
        None => None,
    }
}

/// Bind a loopback-only listener on `first`, or on the next free port when it is taken, up to
/// `tries` ports in all.
pub fn bind_with_fallback(first: u16, tries: u16) -> Result<std::net::TcpListener> {
    let mut last = Error::new(ErrorKind::AddrInUse, "no port to try");
    for port in (first..=u16::MAX).take(usize::from(tries.max(1))) {
        match std::net::TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => return Ok(l),
            // In use; Windows reports a port another program holds exclusively as denied.
            Err(e) if matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

impl App {
    /// The folder of the token files: `<data folder>/control` (the app's `CONTROL_DIR` replaces it).
    fn control_dir(&self) -> Option<PathBuf> {
        match self.custom_control_dir() {
            Some(d) => Some(PathBuf::from(d)),
            None => Some((self.data_dir)()?.join("control")),
        }
    }

    /// The folder the app's `CONTROL_DIR` names in place of the default one.
    fn custom_control_dir(&self) -> Option<OsString> {
        (self.env)("CONTROL_DIR").filter(|d| !d.is_empty())
    }

    /// The token file of the app listening on `port`: `<data folder>/control/<port>.token`
    /// (the app's `CONTROL_DIR` replaces the folder).
    pub fn token_path(&self, port: u16) -> Option<PathBuf> {
        Some(self.control_dir()?.join(format!("{port}.token")))
    }

    /// The discovery file: the port of the most recently started app, kept for programs that read
    /// it; [`App::find_app`] reads each app's own files first. It holds only the port; the token
    /// stays in its own file.
    pub fn current_port_path(&self) -> Option<PathBuf> {
        Some(self.control_dir()?.join("current.port"))
    }

    /// Record `port` as the running app's discovery file. In the default folder (the user's own
    /// local app data) on Windows it skips `icacls` because other users cannot write there; when
    /// `CONTROL_DIR` names a custom folder whose permissions are unknown, it restricts the
    /// temporary file with `restrict_to_user` before writing the port and renaming it into place.
    pub fn write_current_port(&self, port: u16) -> Result<PathBuf> {
        #[cfg(windows)]
        let restrict = |p: &Path| restrict_to_user(p, true);
        #[cfg(not(windows))]
        let restrict = |_: &Path| Ok(());
        self.write_current_port_with(port, restrict)
    }

    fn write_current_port_with(&self, port: u16, restrict: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
        let custom_folder = self.custom_control_dir().is_some();
        let path = self.current_port_path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no data folder"))?;
        write_port_file_with(&path, port, |p| if custom_folder { restrict(p) } else { Ok(()) })?;
        Ok(path)
    }

    /// The port the discovery file names, if there is one.
    pub fn read_current_port(&self) -> Option<u16> {
        parse_port(&std::fs::read_to_string(self.current_port_path()?).ok().filter(|t| t.len() <= 64)?)
    }

    /// The port a client with no port connects to. Of the control channels whose process file
    /// carries [`CHANNEL_MARK`], whose process still runs and whose port listens, it takes the one
    /// whose token file is newest: the app started last. With none (an app from before the mark),
    /// it takes the port the discovery file names, if that port listens.
    pub fn find_app(&self) -> Option<u16> {
        self.find_app_with(listens)
    }

    fn find_app_with(&self, listens: impl Fn(u16) -> bool) -> Option<u16> {
        let entries = self.control_dir().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten();
        let mut channels: Vec<_> = entries
            .filter_map(|entry| {
                let path = entry.path();
                let port = path.extension().filter(|e| *e == "token").and(path.file_stem()?.to_str()).and_then(parse_port)?;
                let (pid, start, marked) = read_pid_fields(&pid_path(&path))?;
                let modified = entry.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
                marked.then_some((modified, port, pid, start))
            })
            .collect();
        channels.sort_unstable_by(|a, b| b.cmp(a));
        channels
            .into_iter()
            .find(|&(_, port, pid, start)| !writer_exited(pid, start) && listens(port))
            .map(|(_, port, _, _)| port)
            .or_else(|| self.read_current_port().filter(|&port| listens(port)))
    }

    /// Remove the discovery file (and its process file) at exit, unless a later app has taken it
    /// over: it names another port, or another launch now holds this port's token file. Under
    /// Flatpak every instance has its own loopback, so two windows can listen on the same port
    /// number and write the same file names; the one closing first must leave the other's (#8794).
    /// Run it after [`remove_token_file`], which takes this launch's own token file away first.
    pub fn remove_current_port(&self, port: u16, token: &str) {
        if let (Some(current), Some(file)) = (self.current_port_path(), self.token_path(port)) {
            remove_discovery(&current, &file, port, token);
        }
    }

    /// A token set on purpose with the app's `CONTROL_TOKEN` (test harnesses, sandboxed packages
    /// whose data folder the client can't see), if it is long enough.
    pub fn env_token(&self) -> Option<String> {
        (self.env)("CONTROL_TOKEN").and_then(|v| v.into_string().ok()).map(|t| t.trim().to_string()).filter(|t| t.len() >= MIN_TOKEN_LEN)
    }

    /// The token a client sends to the app on `port`: `explicit` (`--token`), else the app's
    /// `CONTROL_TOKEN`, else the app's token file.
    pub fn client_token(&self, port: u16, explicit: Option<&str>) -> Option<ClientToken> {
        if let Some(t) = explicit.map(str::trim).filter(|t| !t.is_empty()) {
            return Some(ClientToken { token: t.to_string(), file: None, app: *self });
        }
        if let Some(t) = self.env_token() {
            return Some(ClientToken { token: t, file: None, app: *self });
        }
        // Read directly, not through any agent's file scope: the app's own file.
        read_token_file(&self.token_path(port)?, *self)
    }

    /// Write `token` to `path`, readable and writable only by the user: the folder is made `0700`
    /// and the file `0600` on Unix; on Windows the file's inherited permissions are replaced by one
    /// entry for the user (`icacls`) before the token goes in; when that fails, the still empty file
    /// is removed and no token is written. A file left by an earlier launch is replaced. The process
    /// file beside it ([`pid_path`]) records this process, best effort. `channel`: the file is
    /// the app's control channel's, which [`App::find_app`] finds, so the process file carries
    /// [`CHANNEL_MARK`]; the app's other endpoints (the agent chat's) leave it out.
    pub fn write_token_file(&self, path: &Path, token: &str, channel: bool) -> Result<()> {
        #[cfg(windows)]
        let restrict = |p: &Path| restrict_to_user(p, self.custom_control_dir().is_some());
        #[cfg(not(windows))]
        let restrict = |_: &Path| Ok(());
        write_token_file_with(path, token, channel, restrict)
    }
}

fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|p| *p != 0)
}

/// [`App::remove_current_port`] on given files: `current` is the discovery file, `file` the token
/// file of `port`.
fn remove_discovery(current: &Path, file: &Path, port: u16, token: &str) {
    let named = std::fs::read_to_string(current).ok().filter(|t| t.len() <= 64).and_then(|t| parse_port(&t));
    if named != Some(port) || held_by_another(file, token) {
        return;
    }
    let _ = std::fs::remove_file(current);
    let _ = std::fs::remove_file(pid_path(current));
}

/// A client token and, when it came from a token file, where that file is.
pub struct ClientToken {
    pub token: String,
    pub file: Option<TokenSource>,
    /// The app it is for, named in an explanation.
    pub app: App,
}

/// The token file a client read: its path, when it was written and the process that wrote it.
pub struct TokenSource {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    /// From `<port>.pid`: the writer's process id and, on Linux, its start time.
    pub writer: Option<(u32, Option<u64>)>,
}

impl ClientToken {
    /// The app's `error`, and for a refused token read from a file, which file it was, when it
    /// was written and whether the instance that wrote it has exited. Never the token itself.
    pub fn explain_error(&self, error: &str) -> String {
        let Some(src) = &self.file else { return error.to_string() };
        if !error.starts_with("unauthorized") {
            return error.to_string();
        }
        let written = src
            .modified
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|t| (self.app.utc)(t.as_secs()))
            .unwrap_or_else(|| "at an unknown time".into());
        let age = src.modified.and_then(|t| t.elapsed().ok()).map(|d| format!(" ({} s ago)", d.as_secs())).unwrap_or_default();
        let path = src.path.display();
        let name = self.app.name;
        match src.writer.filter(|(pid, start)| writer_exited(*pid, *start)) {
            Some((pid, _)) => format!(
                "{error}; stale token file from an instance that exited (process {pid}): {path}, written {written}{age}; delete that file or restart {name}"
            ),
            None => format!("{error}; token from {path}, written {written}{age}; if {name} was force-quit, restart it or delete that file"),
        }
    }
}

/// Files bigger than this are not token files.
const MAX_TOKEN_FILE: u64 = 4096;

fn read_token_file(path: &Path, app: App) -> Option<ClientToken> {
    let f = std::fs::File::open(path).ok()?;
    let modified = f.metadata().ok().and_then(|m| m.modified().ok());
    let mut text = String::new();
    f.take(MAX_TOKEN_FILE + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_TOKEN_FILE {
        return None;
    }
    let token = text.trim();
    if token.is_empty() {
        return None;
    }
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let writer = read_pid_file(&pid_path(&path));
    Some(ClientToken { token: token.to_string(), file: Some(TokenSource { path, modified, writer }), app })
}

/// The process file beside the token file `path`: `7878.token` → `7878.pid`.
pub fn pid_path(path: &Path) -> PathBuf {
    path.with_extension("pid")
}

/// The last field of `<port>.pid` when the token file is the app's control channel's, not
/// another endpoint's ([`App::write_token_file`]).
pub const CHANNEL_MARK: &str = "control";

/// `<pid> [<start time>]`; anything else (or no file) is no information.
fn read_pid_file(path: &Path) -> Option<(u32, Option<u64>)> {
    read_pid_fields(path).map(|(pid, start, _)| (pid, start))
}

/// `<pid> [<start time>] [control]`: the process, its start time and whether it carries
/// [`CHANNEL_MARK`].
fn read_pid_fields(path: &Path) -> Option<(u32, Option<u64>, bool)> {
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(256).read_to_string(&mut text).ok()?;
    let mut fields = text.split_whitespace();
    let pid = fields.next()?.parse::<u32>().ok().filter(|&pid| pid > 0)?;
    let rest: Vec<&str> = fields.collect();
    Some((pid, rest.first().and_then(|s| s.parse().ok()), rest.contains(&CHANNEL_MARK)))
}

/// Whether something accepts a connection on loopback `port`; a file left by an app that crashed
/// names a closed port.
fn listens(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(500)).is_ok()
}

/// Whether the process that wrote a token file is known to be gone: not running, or its id now
/// belongs to a process that started at another time. Unknown counts as running.
fn writer_exited(pid: u32, start: Option<u64>) -> bool {
    process_running(pid) == Some(false) || start.zip(process_start(pid)).is_some_and(|(saved, now)| saved != now)
}

/// Whether process `pid` runs; `None` when that can't be found out.
fn process_running(pid: u32) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        if !Path::new("/proc/self").exists() {
            return None;
        }
        match std::fs::metadata(format!("/proc/{pid}")) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let output = std::process::Command::new("ps").args(["-p", &pid.to_string(), "-o", "pid="]).output().ok()?;
        if output.status.success() {
            return Some(true);
        }
        (output.status.code() == Some(1) && output.stdout.iter().all(u8::is_ascii_whitespace)).then_some(false)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        if !output.status.success() || output.stdout.is_empty() {
            return None;
        }
        // `"image","pid",…` per process; with no match, a message line without a pid.
        let text = String::from_utf8_lossy(&output.stdout);
        Some(text.lines().any(|line| line.split("\",\"").nth(1).and_then(|s| s.trim_matches('"').parse::<u32>().ok()) == Some(pid)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        None
    }
}

/// Linux: the process's start time (clock ticks after boot), which tells a reused id apart.
fn process_start(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let mut stat = String::new();
        std::fs::File::open(format!("/proc/{pid}/stat")).ok()?.take(4096).read_to_string(&mut stat).ok()?;
        stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// `a == b`, taking the same time wherever they differ.
pub fn tokens_match(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// [`App::write_token_file`], with `restrict` limiting the new file to the user (Windows).
fn write_token_file_with(path: &Path, token: &str, channel: bool, restrict: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let dir = path.parent().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "no folder"))?;
    std::fs::create_dir_all(dir)?;
    let _ = std::fs::remove_file(path);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        opts.mode(0o600);
    }
    let opened = opts.open(path)?;
    // On a refusal the file goes with the closure, so it is closed before it is removed.
    let mut f = match restrict(path).map(|()| opened) {
        Ok(f) => f,
        Err(e) => {
            let _ = std::fs::remove_file(path);
            return Err(e);
        }
    };
    f.write_all(token.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    let pid = std::process::id();
    let start = process_start(pid).map(|start| format!(" {start}")).unwrap_or_default();
    let mark = if channel { format!(" {CHANNEL_MARK}") } else { String::new() };
    let line = format!("{pid}{start}{mark}\n");
    // Replaced as the token file is, never written through a link planted in its place, which
    // would have this launch overwrite the file the link points to.
    let pid_file = pid_path(path);
    let _ = std::fs::remove_file(&pid_file);
    let _ = std::fs::OpenOptions::new().write(true).create_new(true).open(&pid_file).and_then(|mut f| f.write_all(line.as_bytes()));
    Ok(())
}

/// Write `port` to the discovery file `path` atomically: create the parent folder (`0700` on
/// Unix), create a unique sibling temporary file (`create_new`, `0600` on Unix), apply `restrict`
/// before writing the port, then rename it over `path`, avoiding symlink traversal.
fn write_port_file_with(path: &Path, port: u16, restrict: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let dir = path.parent().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "no folder"))?;
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("current.port");
    let pid = std::process::id();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut created = None;
    for _ in 0..64 {
        let seq = NEXT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = dir.join(format!(".{name}.{pid}.{seq}.tmp"));
        match opts.open(&candidate) {
            Ok(opened) => {
                created = Some((candidate, opened));
                break;
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let Some((tmp, opened)) = created else {
        return Err(Error::new(ErrorKind::AlreadyExists, "could not create temporary port file"));
    };
    // On a refusal the file goes with the closure, so it is closed before it is removed.
    let mut f = match restrict(&tmp).map(|()| opened) {
        Ok(f) => f,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    };
    let write_res = (|| -> Result<()> {
        writeln!(f, "{port}")?;
        f.sync_all()?;
        Ok(())
    })();
    drop(f);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = rename_with_retry(|| std::fs::rename(&tmp, path), cfg!(windows), std::thread::sleep) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Short bounded waits (ms) when Windows refuses a discovery-file rename with access-denied or a
/// sharing violation while another reader/indexer temporarily holds `current.port`.
const PORT_RENAME_WAITS_MS: [u64; 8] = [1, 2, 4, 8, 16, 32, 64, 128];

fn refused_by_windows(error: &Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32))
}

fn rename_with_retry(mut rename: impl FnMut() -> Result<()>, windows: bool, mut wait: impl FnMut(std::time::Duration)) -> Result<()> {
    let mut result = rename();
    if !windows {
        return result;
    }
    for milliseconds in PORT_RENAME_WAITS_MS {
        if !result.as_ref().is_err_and(refused_by_windows) {
            return result;
        }
        wait(std::time::Duration::from_millis(milliseconds));
        result = rename();
    }
    result
}

/// Remove a token file this launch wrote, and its process file, while it still holds `token`.
/// Another launch may have written the same file since (a second window on the same port,
/// #8794); its file stays. The process id can't tell the two apart, as every Flatpak instance
/// has the same one, but each launch's token is its own.
pub fn remove_token_file(path: &Path, token: &str) {
    if read_token(path).is_some_and(|held| tokens_match(&held, token.trim())) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(pid_path(path));
    }
}

/// The token a token file holds, trimmed; `None` when there is no readable token file.
fn read_token(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(MAX_TOKEN_FILE + 1).read_to_string(&mut text).ok()?;
    let token = text.trim();
    (text.len() as u64 <= MAX_TOKEN_FILE && !token.is_empty()).then(|| token.to_string())
}

/// Whether the token file at `path` holds a token other than `token`: another launch's.
fn held_by_another(path: &Path, token: &str) -> bool {
    read_token(path).is_some_and(|held| !tokens_match(&held, token.trim()))
}

/// How long `icacls` may take (#6145). It finishes at once; on some computers the new process
/// is left suspended (security software holding it), and waiting on it without a limit froze
/// the app.
#[cfg(windows)]
const ICACLS_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How a run of `icacls` ended.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IcaclsEnd {
    Succeeded,
    Failed,
    /// It didn't finish within [`ICACLS_LIMIT`] and was ended.
    TimedOut,
}

/// Whether a token may go into a file after `icacls` ended this way. `custom_folder`: the file is
/// in the folder the app's `CONTROL_DIR` names. A timeout is accepted only in the default folder,
/// the user's own local app data, which other users can't read by default; nothing is known about
/// the permissions of any other folder.
#[cfg(any(windows, test))]
fn restriction_result(end: IcaclsEnd, custom_folder: bool, path: &Path) -> Result<()> {
    match end {
        IcaclsEnd::Succeeded => Ok(()),
        IcaclsEnd::TimedOut if !custom_folder => Ok(()),
        IcaclsEnd::TimedOut => Err(Error::new(ErrorKind::TimedOut, format!("icacls did not finish in time to restrict {}", path.display()))),
        IcaclsEnd::Failed => Err(Error::other(format!("icacls failed to restrict {}", path.display()))),
    }
}

#[cfg(all(windows, test))]
thread_local! {
    static RESTRICT_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Windows: drop inherited entries and grant only the current user full access. An `icacls`
/// that doesn't finish in time is ended, and [`restriction_result`] decides what that means.
#[cfg(windows)]
fn restrict_to_user(path: &Path, custom_folder: bool) -> Result<()> {
    use std::os::windows::process::CommandExt;
    #[cfg(test)]
    RESTRICT_CALLS.with(|c| c.set(c.get() + 1));
    let user = std::env::var("USERNAME").map_err(|_| Error::other("USERNAME is not set"))?;
    let domain = std::env::var("USERDOMAIN").ok().filter(|d| !d.is_empty());
    let who = domain.map_or(user.clone(), |d| format!("{d}\\{user}"));
    let child = std::process::Command::new("icacls")
        .arg(path)
        .args(["/inheritance:r", "/grant:r", &format!("{who}:F")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()?;
    let end = match wait_within(child, ICACLS_LIMIT)? {
        Some(status) if status.success() => IcaclsEnd::Succeeded,
        Some(_) => IcaclsEnd::Failed,
        None => IcaclsEnd::TimedOut,
    };
    restriction_result(end, custom_folder, path)
}

/// Wait for `child` at most `limit`: its exit status, or `None` (and the child ended) when it
/// hasn't finished by then.
#[cfg(any(windows, test))]
fn wait_within(mut child: std::process::Child, limit: std::time::Duration) -> Result<Option<std::process::ExitStatus>> {
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if start.elapsed() >= limit {
            // Not waited for afterwards: a suspended process may not end at once.
            let _ = child.kill();
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Removes the token file (path, token) when the app ends, while it still holds that token.
pub struct TokenFile(pub PathBuf, pub String);

impl Drop for TokenFile {
    fn drop(&mut self) {
        remove_token_file(&self.0, &self.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app with no data folder and no environment, whose times read `t<seconds>`.
    const TEST: App = App { name: "TestCraft", data_dir: || None, env: |_| None, utc: |secs| format!("t{secs}"), default_port: 27878 };

    /// #6145: a child that doesn't finish in time is given up on, not waited for forever.
    #[cfg(unix)]
    #[test]
    fn a_slow_child_is_waited_for_only_so_long() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let slow = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        assert!(wait_within(slow, Duration::from_millis(200)).unwrap().is_none());
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        let quick = std::process::Command::new("true").spawn().unwrap();
        assert!(wait_within(quick, Duration::from_secs(5)).unwrap().is_some_and(|s| s.success()));
        let failing = std::process::Command::new("false").spawn().unwrap();
        assert!(wait_within(failing, Duration::from_secs(5)).unwrap().is_some_and(|s| !s.success()));
    }

    /// #6145's freeze fix stays in the default folder, the user's own; a folder picked with
    /// the app's `CONTROL_DIR` gets no token unless the file was really restricted.
    #[test]
    fn only_the_default_folder_accepts_an_icacls_that_timed_out() {
        let path = Path::new("control/7878.token");
        for custom in [false, true] {
            assert!(restriction_result(IcaclsEnd::Succeeded, custom, path).is_ok());
            assert!(restriction_result(IcaclsEnd::Failed, custom, path).is_err());
        }
        assert!(restriction_result(IcaclsEnd::TimedOut, false, path).is_ok());
        let e = restriction_result(IcaclsEnd::TimedOut, true, path).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::TimedOut);
        assert!(e.to_string().contains("7878.token"), "{e}");
    }

    /// A file that couldn't be restricted is removed, empty and with no process file beside it, and
    /// the error goes to the caller. A restricted one gets its token.
    #[test]
    fn a_token_file_that_could_not_be_restricted_is_removed() {
        let dir = std::env::temp_dir().join(format!("solidcraft-control-restrict-{}", std::process::id()));
        let path = dir.join("7879.token");
        let e = write_token_file_with(&path, "secret-token", true, |p| {
            assert_eq!(std::fs::read(p).unwrap(), b"", "restricted before the token goes in");
            restriction_result(IcaclsEnd::TimedOut, true, p)
        })
        .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::TimedOut);
        assert!(!path.exists() && !pid_path(&path).exists());
        write_token_file_with(&path, "secret-token", true, |p| restriction_result(IcaclsEnd::TimedOut, false, p)).unwrap();
        assert_eq!(read_token(&path).as_deref(), Some("secret-token"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tokens_compare_whole() {
        assert!(tokens_match("abc123", "abc123"));
        assert!(!tokens_match("abc123", "abc124"));
        assert!(!tokens_match("abc123", "abc12"));
        assert!(!tokens_match("", "a"));
    }

    /// The preference starts the listener by default, off it doesn't, and a port given on the
    /// command line or in the environment wins over it either way.
    #[test]
    fn the_preference_decides_unless_a_port_is_given() {
        assert_eq!(plan(None, true), Some(Listen::Default));
        assert_eq!(plan(None, false), None);
        assert_eq!(plan(Some(7878), false), Some(Listen::Exact(7878)));
        assert_eq!(plan(Some(7878), true), Some(Listen::Exact(7878)));
    }

    /// A taken port falls through to the next free one, on loopback only; a run of taken ports
    /// is an error, not a hang.
    #[test]
    fn a_taken_port_falls_back_to_the_next_free_one() {
        let first = bind_with_fallback(TEST.default_port, PORT_TRIES).unwrap();
        let a = first.local_addr().unwrap();
        assert!(a.ip().is_loopback() && (TEST.default_port..TEST.default_port + PORT_TRIES).contains(&a.port()), "{a}");
        let second = bind_with_fallback(a.port(), PORT_TRIES).unwrap();
        assert!(second.local_addr().unwrap().port() > a.port());
        assert!(bind_with_fallback(a.port(), 1).is_err());
    }

    #[test]
    fn the_discovery_file_holds_a_port() {
        assert_eq!(parse_port("27879\n"), Some(27879));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("70000"), None);
        assert_eq!(parse_port("nope"), None);
        let dir = std::env::temp_dir().join(format!("solidcraft-current-port-{}", std::process::id()));
        let path = dir.join("current.port");
        write_port_file_with(&path, 27881, |_| Ok(())).unwrap();
        assert_eq!(parse_port(&std::fs::read_to_string(&path).unwrap()), Some(27881));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A one-line token file (and one with no process file) still reads.
    #[test]
    fn a_token_file_reads_with_and_without_its_process_file() {
        let dir = std::env::temp_dir().join(format!("solidcraft-control-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("7879.token");
        std::fs::write(&path, "legacy-token\n").unwrap();
        let client = read_token_file(&path, TEST).unwrap();
        assert_eq!(client.token, "legacy-token");
        let src = client.file.as_ref().unwrap();
        assert_eq!(src.path, std::fs::canonicalize(&path).unwrap());
        assert!(src.modified.is_some() && src.writer.is_none());
        std::fs::write(pid_path(&path), "not a pid\n").unwrap();
        assert!(read_token_file(&path, TEST).unwrap().file.unwrap().writer.is_none());
        std::fs::write(&path, "x".repeat(4097)).unwrap();
        assert!(read_token_file(&path, TEST).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refused token's explanation names the app and writes the time as the app does.
    #[test]
    fn an_explanation_names_the_app() {
        let file = Some(TokenSource { path: PathBuf::from("7878.token"), modified: Some(UNIX_EPOCH), writer: None });
        let client = ClientToken { token: "secret-token".into(), file, app: TEST };
        let error = client.explain_error("unauthorized");
        assert!(error.contains("written t0 (") && error.contains("if TestCraft was force-quit"), "{error}");
        assert!(!error.contains("secret-token"), "{error}");
        let explicit = TEST.client_token(0, Some("explicit-token")).unwrap();
        assert!(explicit.token == "explicit-token" && explicit.file.is_none());
        assert_eq!(explicit.explain_error("unauthorized"), "unauthorized");
    }

    /// A process file naming a process that has exited marks the token file stale.
    /// Where the process inspector cannot run (a sandboxed test runner), the exit
    /// is unknown, and the explanation must not claim it.
    #[cfg(any(unix, windows))]
    #[test]
    fn a_token_file_from_an_exited_process_is_stale() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "auth::tests::tokens_compare_whole"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(child.wait().unwrap().success());
        let source = |writer| Some(TokenSource { path: PathBuf::from("7878.token"), modified: None, writer });
        let stale = ClientToken { token: "secret-token".into(), file: source(Some((pid, None))), app: TEST };
        let error = stale.explain_error("unauthorized");
        match process_running(pid) {
            Some(false) => {
                assert!(error.contains(&format!("stale token file from an instance that exited (process {pid}): 7878.token")), "{error}");
            }
            None => assert!(!error.contains("stale") && error.contains("restart it or delete that file"), "{error}"),
            Some(true) => panic!("the reaped child {pid} is reported as running"),
        }
        assert!(!error.contains("secret-token"));
        let live = ClientToken { token: "t".into(), file: source(Some((std::process::id(), process_start(std::process::id())))), app: TEST };
        assert!(!live.explain_error("unauthorized").contains("stale"));
        #[cfg(target_os = "linux")]
        {
            let reused = process_start(std::process::id()).map(|s| s + 1);
            let reused = ClientToken { token: "t".into(), file: source(Some((std::process::id(), reused))), app: TEST };
            assert!(reused.explain_error("unauthorized").contains("stale token file"));
        }
    }

    /// The token file is the user's alone, and a client reads it back.
    #[cfg(unix)]
    #[test]
    fn the_token_file_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("solidcraft-control-auth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("control/7878.token");
        std::fs::create_dir_all(dir.join("control")).unwrap();
        std::fs::write(&path, "stale").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        TEST.write_token_file(&path, "0123456789abcdef0123456789abcdef", true).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "0123456789abcdef0123456789abcdef");
        let writer = read_token_file(&path, TEST).unwrap().file.unwrap().writer;
        assert_eq!(writer.map(|(pid, _)| pid), Some(std::process::id()));
        drop(TokenFile(path.clone(), "0123456789abcdef0123456789abcdef".into()));
        assert!(!path.exists() && !pid_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #8794: under Flatpak two windows can listen on the same port number (each has its own
    /// loopback) and write the same files. The one closing first leaves the other's token, process
    /// and discovery files; the last one takes them all away, `current.pid` too.
    #[test]
    fn a_closing_launch_leaves_another_launchs_files() {
        let dir = std::env::temp_dir().join(format!("solidcraft-control-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (file, current) = (dir.join("27878.token"), dir.join("current.port"));
        let (first, second) = ("a".repeat(64), "b".repeat(64));
        // The first window, then the second on the same port, each writing both files.
        for token in [&first, &second] {
            TEST.write_token_file(&file, token, true).unwrap();
            TEST.write_token_file(&current, "27878", false).unwrap();
        }
        // The first closes: the second's files stay.
        remove_token_file(&file, &first);
        remove_discovery(&current, &file, 27878, &first);
        assert_eq!(read_token(&file).as_deref(), Some(second.as_str()));
        assert!(pid_path(&file).exists() && current.exists() && pid_path(&current).exists());
        // Another port named in the discovery file is another app's too.
        remove_discovery(&current, &file, 27879, &second);
        assert!(current.exists());
        // The second closes: nothing of either is left.
        remove_token_file(&file, &format!(" {second}\n"));
        remove_discovery(&current, &file, 27878, &second);
        assert!(!file.exists() && !pid_path(&file).exists() && !current.exists() && !pid_path(&current).exists());
        // With no token file left (removed by hand, or never written), the discovery file of the
        // port still goes; a missing file is no error.
        TEST.write_token_file(&current, "27878", false).unwrap();
        remove_token_file(&file, &second);
        remove_discovery(&current, &file, 27878, &second);
        assert!(!current.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #33948: a client finds the app from each app's own files. The app started last wins; when it
    /// quits, the other is still found. A file whose process exited, a port that doesn't listen and
    /// the agent chat's endpoint (no mark) are never taken; the discovery file only serves an app
    /// from before the mark.
    #[test]
    fn a_client_finds_the_running_channel_started_last() {
        thread_local! {
            static DIR: std::cell::RefCell<Option<OsString>> = const { std::cell::RefCell::new(None) };
        }
        let app = App { env: |k| DIR.with(|d| if k == "CONTROL_DIR" { d.borrow().clone() } else { None }), ..TEST };
        let dir = std::env::temp_dir().join(format!("solidcraft-control-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DIR.with(|d| *d.borrow_mut() = Some(dir.clone().into_os_string()));
        let write = |port: u16, channel: bool, secs: u64| {
            let path = dir.join(format!("{port}.token"));
            write_token_file_with(&path, &format!("token-{port}"), channel, |_| Ok(())).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
            path
        };
        let all = |_: u16| true;
        // Two apps, then the chat endpoint of the second, started last of all.
        write(27878, true, 1000);
        let second = write(27879, true, 2000);
        let current = dir.join("current.port");
        write_port_file_with(&current, 27879, |_| Ok(())).unwrap();
        write(50000, false, 3000);
        assert_eq!(read_pid_fields(&pid_path(&second)).map(|(pid, _, marked)| (pid, marked)), Some((std::process::id(), true)));
        assert_eq!(app.find_app_with(all), Some(27879));
        assert_eq!(app.find_app_with(|port| port != 27879), Some(27878), "a port that doesn't listen");
        // The second quits and takes the discovery file with it; the first is still found.
        remove_token_file(&second, "token-27879");
        remove_discovery(&current, &second, 27879, "token-27879");
        assert!(!current.exists());
        assert_eq!(app.find_app_with(all), Some(27878));
        // A newer file whose process has exited is skipped, where the exit can be found out.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "auth::tests::tokens_compare_whole"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(child.wait().unwrap().success());
        let stale = write(27880, true, 4000);
        std::fs::write(pid_path(&stale), format!("{pid} {CHANNEL_MARK}\n")).unwrap();
        if process_running(pid) == Some(false) {
            assert_eq!(app.find_app_with(all), Some(27878));
        }
        // The main channel off: the chat endpoint is never found; an older app's discovery file is.
        for port in [27878, 27880] {
            remove_token_file(&dir.join(format!("{port}.token")), &format!("token-{port}"));
        }
        assert_eq!(app.find_app_with(all), None);
        write_port_file_with(&current, 27881, |_| Ok(())).unwrap();
        assert_eq!(app.find_app_with(all), Some(27881));
        assert_eq!(app.find_app_with(|port| port != 27881), None);
        DIR.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `write_current_port` / `read_current_port` round-trips (including updates and clearing)
    /// without invoking `icacls`, while `write_token_file` still applies restricted permissions.
    #[test]
    fn write_current_port_round_trip_skips_icacls_while_tokens_remain_restricted() {
        thread_local! {
            static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
        }
        let scoped = App {
            name: "TestCraft",
            data_dir: || TEST_DIR.with(|d| d.borrow().clone()),
            env: |_| None,
            utc: |secs| format!("t{secs}"),
            default_port: 27878,
        };
        struct DirGuard(PathBuf);
        impl Drop for DirGuard {
            fn drop(&mut self) {
                TEST_DIR.with(|d| *d.borrow_mut() = None);
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        assert_eq!(TEST.write_current_port(27878).unwrap_err().kind(), ErrorKind::NotFound);

        let dir = std::env::temp_dir().join(format!("solidcraft-control-port-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        TEST_DIR.with(|d| *d.borrow_mut() = Some(dir.clone()));
        let _guard = DirGuard(dir.clone());

        assert_eq!(scoped.read_current_port(), None);

        #[cfg(windows)]
        RESTRICT_CALLS.with(|c| c.set(0));

        let port_path = scoped.write_current_port(27878).unwrap();
        assert_eq!(port_path, dir.join("control").join("current.port"));
        assert_eq!(scoped.read_current_port(), Some(27878));
        #[cfg(windows)]
        assert_eq!(RESTRICT_CALLS.with(|c| c.get()), 0, "write_current_port must not invoke icacls");

        // Updating overwrites atomically with no leftover temp files.
        scoped.write_current_port(27879).unwrap();
        assert_eq!(scoped.read_current_port(), Some(27879));
        #[cfg(windows)]
        assert_eq!(RESTRICT_CALLS.with(|c| c.get()), 0, "updating current.port must not invoke icacls");
        // Default folder skips `restrict` completely (never calls `restrict_to_user` / `icacls`).
        scoped.write_current_port_with(27880, |_| panic!("restrict must not be invoked in default folder")).unwrap();
        assert_eq!(scoped.read_current_port(), Some(27880));
        let entries: Vec<_> = std::fs::read_dir(port_path.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("current.port")]);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&port_path), 0o600);
            assert_eq!(mode(port_path.parent().unwrap()), 0o700);
        }

        // Token files still go through restricted permissions (icacls on Windows, 0600 on Unix).
        let token = "0123456789abcdef0123456789abcdef";
        let token_path = scoped.token_path(27880).unwrap();
        scoped.write_token_file(&token_path, token, true).unwrap();
        #[cfg(windows)]
        assert_eq!(RESTRICT_CALLS.with(|c| c.get()), 1, "write_token_file must still invoke restrict_to_user");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(read_token(&token_path).as_deref(), Some(token));

        // Clearing removes the discovery file after the launch's token file is removed.
        remove_token_file(&token_path, token);
        scoped.remove_current_port(27880, token);
        assert_eq!(scoped.read_current_port(), None);
        assert!(!port_path.exists());
    }

    #[test]
    fn write_current_port_in_custom_control_dir_restricts_temp_file_before_write_and_rename() {
        thread_local! {
            static CUSTOM_DIR: std::cell::RefCell<Option<OsString>> = const { std::cell::RefCell::new(None) };
        }
        let scoped_custom = App {
            name: "TestCraft",
            data_dir: || None,
            env: |k| CUSTOM_DIR.with(|d| if k == "CONTROL_DIR" { d.borrow().clone() } else { None }),
            utc: |secs| format!("t{secs}"),
            default_port: 27878,
        };
        struct CustomDirGuard(PathBuf);
        impl Drop for CustomDirGuard {
            fn drop(&mut self) {
                CUSTOM_DIR.with(|d| *d.borrow_mut() = None);
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir = std::env::temp_dir().join(format!("solidcraft-control-custom-port-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        CUSTOM_DIR.with(|d| *d.borrow_mut() = Some(dir.as_os_str().to_os_string()));
        let _guard = CustomDirGuard(dir.clone());

        let expected_port_path = dir.join("current.port");
        let mut restricted_paths = Vec::new();
        let written_path = scoped_custom
            .write_current_port_with(27881, |p| {
                assert_ne!(p, expected_port_path, "restriction must run on sibling temp file before rename");
                assert_eq!(std::fs::metadata(p).unwrap().len(), 0, "temp file must be restricted before port is written");
                restricted_paths.push(p.to_path_buf());
                Ok(())
            })
            .unwrap();
        assert_eq!(written_path, expected_port_path);
        assert_eq!(restricted_paths.len(), 1);
        assert_eq!(scoped_custom.read_current_port(), Some(27881));
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("current.port")]);

        // Restriction failure deletes the temporary file and preserves any existing `current.port`.
        let err =
            scoped_custom.write_current_port_with(27882, |_p| Err(Error::new(ErrorKind::TimedOut, "icacls did not finish in time"))).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut);
        assert_eq!(scoped_custom.read_current_port(), Some(27881));
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("current.port")]);

        #[cfg(windows)]
        RESTRICT_CALLS.with(|c| c.set(0));
        scoped_custom.write_current_port(27883).unwrap();
        assert_eq!(scoped_custom.read_current_port(), Some(27883));
        #[cfg(windows)]
        assert_eq!(RESTRICT_CALLS.with(|c| c.get()), 1, "custom CONTROL_DIR must invoke restrict_to_user");
    }

    #[cfg(unix)]
    #[test]
    fn write_port_file_replaces_symlink_without_following_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-control-port-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("outside.txt");
        let port_path = dir.join("current.port");
        std::fs::write(&target, "untouched").unwrap();
        std::os::unix::fs::symlink(&target, &port_path).unwrap();

        write_port_file_with(&port_path, 27880, |_| Ok(())).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "untouched");
        assert!(!std::fs::symlink_metadata(&port_path).unwrap().file_type().is_symlink());
        assert_eq!(parse_port(&std::fs::read_to_string(&port_path).unwrap()), Some(27880));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// As the discovery file: a link planted where the token file or its process file goes is
    /// replaced, and the file it points to is left as it was.
    #[cfg(unix)]
    #[test]
    fn write_token_file_replaces_symlinks_without_following_them() {
        let dir = std::env::temp_dir().join(format!("solidcraft-control-token-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("27880.token");
        let (token_target, pid_target) = (dir.join("token-outside.txt"), dir.join("pid-outside.txt"));
        for (target, link) in [(&token_target, path.clone()), (&pid_target, pid_path(&path))] {
            std::fs::write(target, "untouched").unwrap();
            std::os::unix::fs::symlink(target, &link).unwrap();
        }

        write_token_file_with(&path, "secret-token", true, |_| Ok(())).unwrap();
        for (target, file) in [(&token_target, path.clone()), (&pid_target, pid_path(&path))] {
            assert_eq!(std::fs::read_to_string(target).unwrap(), "untouched", "{}", file.display());
            assert!(!std::fs::symlink_metadata(&file).unwrap().file_type().is_symlink(), "{}", file.display());
        }
        assert_eq!(read_token(&path).as_deref(), Some("secret-token"));
        assert_eq!(read_pid_file(&pid_path(&path)).map(|(pid, _)| pid), Some(std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_port_file_rename_retries_windows_transient_refusals() {
        use std::time::Duration;

        // Windows=true: sharing violation (32) then access denied (5) then Ok succeeds after [1ms, 2ms].
        let mut attempts = 0usize;
        let mut waits = Vec::new();
        rename_with_retry(
            || {
                attempts += 1;
                match attempts {
                    1 => Err(Error::from_raw_os_error(32)),
                    2 => Err(Error::from_raw_os_error(5)),
                    _ => Ok(()),
                }
            },
            true,
            |d| waits.push(d),
        )
        .unwrap();
        assert_eq!(attempts, 3);
        assert_eq!(waits, vec![Duration::from_millis(1), Duration::from_millis(2)]);

        // Windows=false: os error 5 returns immediately with zero waits.
        let mut non_win_attempts = 0usize;
        let mut non_win_waits = Vec::new();
        let err = rename_with_retry(
            || {
                non_win_attempts += 1;
                Err(Error::from_raw_os_error(5))
            },
            false,
            |d| non_win_waits.push(d),
        )
        .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(5));
        assert_eq!(non_win_attempts, 1);
        assert!(non_win_waits.is_empty());

        // Windows=true: non-refusal error (NotFound) returns immediately with zero waits.
        let mut not_found_attempts = 0usize;
        let mut not_found_waits = Vec::new();
        let err = rename_with_retry(
            || {
                not_found_attempts += 1;
                Err(Error::new(ErrorKind::NotFound, "missing"))
            },
            true,
            |d| not_found_waits.push(d),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
        assert_eq!(not_found_attempts, 1);
        assert!(not_found_waits.is_empty());

        // Windows=true: persistent os error 5 stops after PORT_RENAME_WAITS_MS.len() waits and returns Err.
        let mut exhausted_attempts = 0usize;
        let mut exhausted_waits = Vec::new();
        let err = rename_with_retry(
            || {
                exhausted_attempts += 1;
                Err(Error::from_raw_os_error(5))
            },
            true,
            |d| exhausted_waits.push(d),
        )
        .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(5));
        assert_eq!(exhausted_attempts, PORT_RENAME_WAITS_MS.len() + 1);
        assert_eq!(exhausted_waits.len(), PORT_RENAME_WAITS_MS.len());
    }
}
