//! Two writers on one design file (#5467): a design kept in a shared or synced folder can be open
//! on two computers at once, and the second Save would silently replace the first one's work.
//!
//! - **Lock files.** While the desktop app has a design open it keeps a small JSON file next to
//!   it, `.~<file>.lock` ([`lock_path`]): the computer, the user, the app version, the process
//!   and when it was opened and last refreshed, with the process's start time and program name
//!   (#24214). The app refreshes it every [`REFRESH_SECS`] and
//!   removes it on close, so a lock left by a crash or a lost connection goes stale
//!   ([`Lock::is_stale`]) and is ignored instead of blocking anyone; so does one whose process
//!   has ended or whose pid another program took over ([`Lock::status`]), which a reader
//!   may remove ([`remove_stale`]) while a live one never is. It is not a design file, so
//!   the file browser, Open and the recent lists never list it, and failing to write one (a
//!   read-only folder) never stops a design from opening.
//! - **File stamps.** A design remembers its file's size, modification time and content digest.
//!   If only the timestamp differs at the next Save, the digest distinguishes an outside edit
//!   from a sync service adjusting the file time (#24609).
//!
//! The browser build keeps neither: it has no shared folders, and no clock in `std`.

use serde::{Deserialize, Serialize};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

/// How often an open design's lock is written again.
pub const REFRESH_SECS: u64 = 60;
/// A lock not refreshed for this long belongs to an app that is gone (three missed refreshes).
pub const STALE_SECS: u64 = 3 * REFRESH_SECS;
/// Largest lock file read (a real one is a few hundred bytes).
const MAX_LOCK_BYTES: u64 = 4096;

/// A file's size and modification time, with a digest when its contents are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    pub len: u64,
    /// Nanoseconds since the Unix epoch (`None` where the file system keeps no time).
    pub modified_ns: Option<u128>,
    sha256: Option<[u8; 32]>,
}

impl FileStamp {
    fn from_metadata(meta: &std::fs::Metadata) -> Option<Self> {
        let modified_ns = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos());
        meta.is_file().then_some(Self { len: meta.len(), modified_ns, sha256: None })
    }

    pub(crate) fn from_file(file: &std::fs::File) -> Option<Self> {
        Self::from_metadata(&file.metadata().ok()?)
    }

    pub(crate) fn with_bytes(self, bytes: &[u8]) -> Self {
        Self { len: bytes.len() as u64, sha256: Some(solidcraft_format::container::sha256(bytes)), ..self }
    }

    /// Hash at most the stamped length. If the file changes during the read or cannot be read,
    /// keep the original stamp so a subsequent save still warns about the change.
    pub(crate) fn with_file_digest(mut self, file: &mut std::fs::File) -> Self {
        if Self::from_file(file) == Some(self) && file.rewind().is_ok() {
            let digest = crate::safe_write::content_digest(file.take(self.len)).ok();
            if Self::from_file(file) == Some(self) {
                self.sha256 = digest;
            }
        }
        self
    }
}

/// The stamp of the file at `path` now (`None`: it doesn't exist or can't be read; always `None`
/// in the browser). A symbolic link is followed, as a save follows it.
pub fn stamp(path: &str) -> Option<FileStamp> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    FileStamp::from_metadata(&std::fs::metadata(path).ok()?)
}

/// The file at `path` is not the one stamped `known`: something else wrote it since. A file that
/// is gone counts as unchanged (saving puts it back and replaces nobody's work). A file rewritten
/// in place by this process only to add its own caches keeps the content it replaced known, so an
/// open tab still holding those replaced bytes stays in sync while a tab holding an older version
/// is still warned.
pub fn changed_since(path: &str, known: &FileStamp) -> bool {
    differs(path, known) && after_cache_rewrites(path, known).is_none_or(|after| differs(path, &after))
}

struct CacheRewrite {
    path: PathBuf,
    from: [u8; 32],
    after: FileStamp,
}

/// This process's own rewrites of a design's caches: the canonical file path, the digest of the
/// bytes replaced, and the stamp of the file written. A design that holds the replaced bytes is
/// still the one on disk, without colliding across separate files that started with equal bytes.
static CACHE_REWRITES: std::sync::Mutex<Vec<CacheRewrite>> = std::sync::Mutex::new(Vec::new());

const MAX_CACHE_REWRITES: usize = 4096;

fn rewrite_key(path: &Path) -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let raw = path.to_string_lossy();
        if crate::vfs::check(&raw).is_ok()
            && let Ok(full) = crate::vfs::canonicalize(&raw)
        {
            return full;
        }
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
    }
    #[cfg(target_arch = "wasm32")]
    {
        path.to_path_buf()
    }
}

/// A cache-only rewrite replaced the file at `path` holding `before` with the one stamped `after`.
pub fn note_cache_rewrite(path: &Path, before: &[u8], after: FileStamp) {
    let from = solidcraft_format::container::sha256(before);
    if after.sha256 == Some(from) {
        return;
    }
    let key = rewrite_key(path);
    let mut rewrites = CACHE_REWRITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    rewrites.retain(|entry| entry.path != key || entry.from != from);
    if rewrites.len() >= MAX_CACHE_REWRITES {
        rewrites.remove(0);
    }
    rewrites.push(CacheRewrite { path: key, from, after });
}

/// The stamp of the file at `path` after this process's cache rewrites of the one stamped `known`.
fn after_cache_rewrites(path: &str, known: &FileStamp) -> Option<FileStamp> {
    let mut at = known.sha256;
    let key = rewrite_key(Path::new(path));
    let rewrites = CACHE_REWRITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut found = None;
    for _ in 0..rewrites.len() {
        let Some(entry) = rewrites.iter().find(|entry| entry.path == key && Some(entry.from) == at) else {
            break;
        };
        found = Some(entry.after);
        at = entry.after.sha256;
    }
    found
}

fn differs(path: &str, known: &FileStamp) -> bool {
    if cfg!(target_arch = "wasm32") {
        return false;
    }
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    let Some(now) = FileStamp::from_metadata(&meta) else { return true };
    if now.len != known.len {
        return true;
    }
    if now.modified_ns == known.modified_ns {
        return false;
    }
    let Some(expected) = known.sha256 else { return true };
    if crate::vfs::check(path).is_err() {
        return true;
    }
    let Ok(mut file) = std::fs::File::open(path) else { return true };
    now.with_file_digest(&mut file).sha256 != Some(expected) || stamp(path) != Some(now)
}

/// The lock file of the design at `path`: `.~<file name>.lock` in the same folder, with the name
/// cut short where that would be too long a name.
pub fn lock_path(path: &Path) -> PathBuf {
    crate::safe_write::name_beside(path, ".~", ".lock")
}

/// Seconds since the Unix epoch (0 in the browser, which keeps no lock files).
pub fn now_secs() -> u64 {
    if cfg!(target_arch = "wasm32") {
        return 0;
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Who has a design open, as its lock file says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
    /// The computer's name.
    pub host: String,
    pub user: String,
    /// The SolidCraft version that wrote it.
    pub app: String,
    pub pid: u32,
    /// When the design was opened, and when the lock was last written (Unix seconds).
    pub opened: u64,
    pub refreshed: u64,
    /// When the process that wrote the lock started (Unix seconds), so a later process that took
    /// over its pid can be told apart (#24214). `None` in a lock an older version wrote, or where
    /// the system does not tell: then the pid alone is judged, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_started: Option<u64>,
    /// The name of the program that wrote the lock (`solidcraft.exe`), for the same purpose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_exe: Option<String>,
}

/// Process start times are read from the system's clock and, on Linux, from its boot time, which
/// can differ by a second between two readings of one process.
const START_SLACK_SECS: u64 = 5;

/// What tells one process from another that later got the same pid. A field the system did not
/// give is `None` and is never compared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessIdentity {
    /// When the process started (Unix seconds).
    pub started: Option<u64>,
    /// The program's name, as the system lists it.
    pub exe: Option<String>,
}

/// What a lookup of a pid found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessState {
    /// A process with this pid is running.
    Running(ProcessIdentity),
    /// No process has this pid (or it has ended and waits to be collected).
    Gone,
    /// It can't be told: the browser, a system the lookup does not support, a pid of 0.
    Unknown,
}

/// Why a lock no longer holds a design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaleReason {
    /// Not refreshed for [`STALE_SECS`] (or dated that far ahead): the app is gone.
    Expired,
    /// Written on this computer by a process that is no longer running.
    DeadProcess,
    /// The pid runs again, but as another process: its start time or program differs from the
    /// lock's.
    RecycledPid,
}

impl StaleReason {
    /// The word a reply uses (`expired`, `dead_process`, `recycled_pid`).
    pub fn key(self) -> &'static str {
        match self {
            StaleReason::Expired => "expired",
            StaleReason::DeadProcess => "dead_process",
            StaleReason::RecycledPid => "recycled_pid",
        }
    }

    /// The reason in words.
    pub fn describe(self) -> &'static str {
        match self {
            StaleReason::Expired => "not refreshed for too long",
            StaleReason::DeadProcess => "its process is no longer running",
            StaleReason::RecycledPid => "its process id now belongs to another program",
        }
    }
}

/// Whether a lock still holds its design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockStatus {
    /// Fresh, and its process is this one or was seen running on this computer.
    Live,
    /// Left behind: no app holds the design any more, so the lock is ignored and may be removed.
    Stale(StaleReason),
    /// Fresh, but its process can't be looked up (another computer or user, an unsupported
    /// system): it holds the design, and is never removed.
    Unknown,
}

impl LockStatus {
    /// The word a reply uses (`live`, `stale`, `unknown`).
    pub fn key(self) -> &'static str {
        match self {
            LockStatus::Live => "live",
            LockStatus::Stale(_) => "stale",
            LockStatus::Unknown => "unknown",
        }
    }
}

impl Lock {
    /// This app's lock on a design opened at `opened`.
    pub fn mine(opened: u64) -> Lock {
        let own = own_identity();
        Lock {
            host: host_name(),
            user: user_name(),
            app: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            opened,
            refreshed: opened,
            process_started: own.started,
            process_exe: own.exe.clone(),
        }
    }

    /// Whether this lock still holds its design at `now`; see [`LockStatus`]. This process's own
    /// lock is live. A lock past the refresh limit is stale on any computer, unless it was written
    /// on this computer by this user and its process is positively identified as still running
    /// (late, not left behind): then it is live. On this computer, for this user, the pid is
    /// looked up: no such process is stale, and so is one that started after the lock's last
    /// refresh or, with no start time to compare, is another program (a recycled pid). A lock
    /// without those two fields (written by an older version) is judged by the pid alone.
    pub fn status(&self, now: u64) -> LockStatus {
        self.status_by(now, process_state)
    }

    /// [`Lock::status`] with `lookup` finding the process, so a test can say what runs.
    pub fn status_by(&self, now: u64, lookup: impl FnOnce(u32) -> ProcessState) -> LockStatus {
        if self.is_mine() {
            return LockStatus::Live;
        }
        let expired = self.is_stale(now);
        // Only a lock of this user counts, as for `owner_is_gone`: other users' processes may be
        // hidden from this one.
        if self.host != host_name() || self.user != user_name() {
            return if expired { LockStatus::Stale(StaleReason::Expired) } else { LockStatus::Unknown };
        }
        match lookup(self.pid) {
            ProcessState::Gone if expired => LockStatus::Stale(StaleReason::Expired),
            ProcessState::Gone => LockStatus::Stale(StaleReason::DeadProcess),
            ProcessState::Unknown if expired => LockStatus::Stale(StaleReason::Expired),
            ProcessState::Unknown => LockStatus::Unknown,
            ProcessState::Running(running) if self.recycled_by(&running) => LockStatus::Stale(StaleReason::RecycledPid),
            // Late, but still the same process (a laptop that was asleep): not left behind.
            ProcessState::Running(running) if expired && !self.confirmed_by(&running) => LockStatus::Stale(StaleReason::Expired),
            ProcessState::Running(_) => LockStatus::Live,
        }
    }

    /// Why a lock whose [`status`](Lock::status) is [`LockStatus::Unknown`] can't be judged here.
    pub fn unknown_why(&self) -> &'static str {
        if self.host != host_name() {
            "written on another computer, whose processes can't be looked up from here"
        } else if self.user != user_name() {
            "written by another user, whose processes may be hidden from this one"
        } else {
            "this system does not tell whether its process is running"
        }
    }

    /// The process now running under this lock's pid is not the one that wrote it: it started at
    /// another time, or is another program. Only what both sides know is compared.
    ///
    /// When both start times are known they decide: the start times differ and the process
    /// started after the lock was last refreshed (a process can't have written a lock before it
    /// existed; start times alone drift when the system clock is stepped, on Linux). The program's
    /// name is the fallback when a start time is missing.
    fn recycled_by(&self, running: &ProcessIdentity) -> bool {
        match (self.process_started.filter(|s| *s > 0), running.started) {
            (Some(a), Some(b)) => a.abs_diff(b) > START_SLACK_SECS && b > self.refreshed.saturating_add(START_SLACK_SECS),
            _ => matches!(
                (self.process_exe.as_deref().filter(|e| !e.is_empty()), running.exe.as_deref()),
                (Some(a), Some(b)) if !same_exe(a, b)
            ),
        }
    }

    /// The running process is positively the one that wrote this lock: a start time or a program
    /// name both sides know agrees (see [`Lock::recycled_by`]). A lock without either is never
    /// confirmed.
    fn confirmed_by(&self, running: &ProcessIdentity) -> bool {
        !self.recycled_by(running)
            && (matches!((self.process_started.filter(|s| *s > 0), running.started), (Some(_), Some(_)))
                || matches!((self.process_exe.as_deref().filter(|e| !e.is_empty()), running.exe.as_deref()), (Some(_), Some(_))))
    }

    /// Not refreshed for [`STALE_SECS`] at `now`: the app that wrote it is gone. A lock dated
    /// further ahead than that (another computer's clock far off) is stale too, so a wrong clock
    /// can't keep a design locked.
    pub fn is_stale(&self, now: u64) -> bool {
        now.saturating_sub(self.refreshed) > STALE_SECS || self.refreshed.saturating_sub(now) > STALE_SECS
    }

    /// Written on this computer by a process that is no longer running (a crash, `kill -9`), so
    /// waiting for it to go stale would only block the design. Our own process is running, so it
    /// is never gone. If the process can't be looked up (the browser, an unsupported system), this
    /// is `false`, which keeps the lock held until it goes stale.
    ///
    /// A different live process may have taken over a dead one's pid; that lock is still treated
    /// as held, the safe side: the wait ends when the lock goes stale.
    ///
    /// Only a lock of this user counts: a system may hide other users' processes (Linux with
    /// `hidepid`), so another user's process that can't be seen may still be running.
    pub fn owner_is_gone(&self) -> bool {
        self.host == host_name() && self.user == user_name() && self.pid != std::process::id() && process_running(self.pid) == Some(false)
    }

    /// Written by this process.
    pub fn is_mine(&self) -> bool {
        self.pid == std::process::id() && self.host == host_name()
    }
}

/// The computer's name ("this computer" when it has none).
pub fn host_name() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let name = gethostname::gethostname().to_string_lossy().trim().to_string();
    #[cfg(target_arch = "wasm32")]
    let name = String::new();
    if name.is_empty() { "this computer".into() } else { name }
}

/// Whether a process with this id is running: `None` when that can't be told (the browser, a
/// system the lookup doesn't support, a pid of 0).
fn process_running(pid: u32) -> Option<bool> {
    match process_state(pid) {
        ProcessState::Running(_) => Some(true),
        ProcessState::Gone => Some(false),
        ProcessState::Unknown => None,
    }
}

/// The process with this id, if one is running, and what identifies it: its start time and
/// program name, as the system lists them.
#[cfg(not(target_arch = "wasm32"))]
pub fn process_state(pid: u32) -> ProcessState {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};
    if pid == 0 {
        return ProcessState::Unknown;
    }
    let pid = Pid::from_u32(pid);
    let Ok(mut system) = System::new() else { return ProcessState::Unknown };
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    match system.process(pid) {
        // A zombie has exited and only waits to be collected.
        Some(p) if p.status() != ProcessStatus::Zombie => {
            let exe = p.name().to_string_lossy().trim().to_string();
            ProcessState::Running(ProcessIdentity { started: Some(p.start_time()).filter(|s| *s > 0), exe: Some(exe).filter(|e| !e.is_empty()) })
        }
        _ => ProcessState::Gone,
    }
}

#[cfg(target_arch = "wasm32")]
pub fn process_state(_pid: u32) -> ProcessState {
    ProcessState::Unknown
}

/// What identifies this process, looked up once: its start time and program name. Where the
/// system does not tell, the program name falls back to this executable's file name and the start
/// time stays unknown.
fn own_identity() -> &'static ProcessIdentity {
    static OWN: std::sync::OnceLock<ProcessIdentity> = std::sync::OnceLock::new();
    OWN.get_or_init(|| {
        let found = match process_state(std::process::id()) {
            ProcessState::Running(identity) => identity,
            ProcessState::Gone | ProcessState::Unknown => ProcessIdentity::default(),
        };
        let exe = found.exe.or_else(|| std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())));
        ProcessIdentity { started: found.started, exe }
    })
}

/// Two program names are the same: case does not matter, and only the first 15 characters count,
/// since Linux lists a program under at most that many.
fn same_exe(a: &str, b: &str) -> bool {
    let cut = |s: &str| s.chars().take(15).collect::<String>().to_lowercase();
    cut(a) == cut(b)
}

fn user_name() -> String {
    ["USER", "USERNAME", "LOGNAME"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty())).unwrap_or_default()
}

/// The lock next to the design at `path`, if there is a readable one. Anything at the lock's path
/// but a regular file (a symbolic link, a device, a FIFO) is no lock and is not opened, and no
/// more than a lock's size is ever read.
pub fn read(path: &Path) -> Option<Lock> {
    read_file(&lock_path(path))
}

/// The lock in the lock file `file` itself, read as [`read`] reads one.
pub fn read_file(file: &Path) -> Option<Lock> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let meta = std::fs::symlink_metadata(file).ok().filter(std::fs::Metadata::is_file)?;
    if meta.len() > MAX_LOCK_BYTES {
        return None;
    }
    let opened = std::fs::File::open(file).ok()?;
    // The path may have been swapped between the two calls; the handle decides.
    if !opened.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    opened.take(MAX_LOCK_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_LOCK_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Another app's fresh lock on the design at `path` at `now`: it is open elsewhere. A lock this
/// computer wrote for a process that has since ended, or whose pid another program took over,
/// counts as stale at once.
pub fn held_elsewhere(path: &Path, now: u64) -> Option<Lock> {
    // A lock not refreshed in time is ignored even when its process still runs, as before.
    read(path).filter(|l| !l.is_mine() && !l.is_stale(now) && !matches!(l.status(now), LockStatus::Stale(_)))
}

/// The stale lock next to the design at `path` at `now`, with why it is stale. Nothing is changed.
pub fn stale_lock(path: &Path, now: u64) -> Option<(Lock, StaleReason)> {
    let lock = read(path)?;
    match lock.status(now) {
        LockStatus::Stale(reason) => Some((lock, reason)),
        LockStatus::Live | LockStatus::Unknown => None,
    }
}

/// Remove the lock file `file` if it holds a stale lock at `now`, and say which one it was. A live
/// lock, one whose process can't be looked up, this process's own, and a file that is no lock are
/// never removed (`Ok(None)`). The lock is read again right before it is removed, so one that was
/// refreshed or replaced meanwhile stays; what remains is the instant between that read and the
/// removal, which a plain file system has no way to close.
pub fn remove_stale(file: &Path, now: u64) -> std::io::Result<Option<(Lock, StaleReason)>> {
    let Some(first) = read_file(file) else { return Ok(None) };
    let LockStatus::Stale(reason) = first.status(now) else { return Ok(None) };
    if read_file(file).as_ref() != Some(&first) {
        return Ok(None);
    }
    match std::fs::remove_file(file) {
        Ok(()) => Ok(Some((first, reason))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// [`remove_stale`] for the lock next to the design at `path`: the design is about to be opened,
/// and the app that held it is gone. Whoever opens the design takes the lock again with
/// [`write`], which replaces a file atomically.
pub fn reclaim_stale(path: &Path, now: u64) -> std::io::Result<Option<(Lock, StaleReason)>> {
    remove_stale(&lock_path(path), now)
}

/// The most lock files [`lock_files_in`] reads from one folder.
pub const MAX_LISTED_LOCKS: usize = 1000;

/// A lock file in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundLock {
    /// The lock file.
    pub file: PathBuf,
    /// The design it belongs to, by file name (`Bracket.sc` for `.~Bracket.sc.lock`).
    pub design: String,
    /// What the file says; `None` when it is not a lock (empty, garbled, too large).
    pub lock: Option<Lock>,
}

/// Whether `name` is the name of a lock file, `.~<design file name>.lock`.
pub fn is_lock_name(name: &str) -> bool {
    name.len() > ".~.lock".len() && name.starts_with(".~") && name.ends_with(".lock")
}

/// The lock files in `folder` (not in its subfolders), by name, and whether more than
/// [`MAX_LISTED_LOCKS`] were there. Only regular files count: a link or folder with such a name
/// is not a lock and is skipped. Empty in the browser, which keeps no lock files.
pub fn lock_files_in(folder: &Path) -> std::io::Result<(Vec<FoundLock>, bool)> {
    if cfg!(target_arch = "wasm32") {
        return Ok((Vec::new(), false));
    }
    let mut found = Vec::new();
    let mut truncated = false;
    for entry in std::fs::read_dir(folder)? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|n| is_lock_name(n)) else { continue };
        let file = entry.path();
        if !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let design = name[2..name.len() - ".lock".len()].to_string();
        found.push((design, file));
    }
    // The first ones by name, whatever order the folder lists them in; only those are read.
    found.sort_by(|a, b| a.1.cmp(&b.1));
    if found.len() > MAX_LISTED_LOCKS {
        found.truncate(MAX_LISTED_LOCKS);
        truncated = true;
    }
    let found = found.into_iter().map(|(design, file)| FoundLock { lock: read_file(&file), design, file }).collect();
    Ok((found, truncated))
}

/// Write `lock` next to the design at `path`, replacing whatever lock is there. A symbolic link
/// at the lock's path is refused and never followed, unlike a save, which follows a link to where
/// the design really lives: the file a link there points to is not this app's to replace.
pub fn write(path: &Path, lock: &Lock) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(lock).map_err(std::io::Error::other)?;
    crate::safe_write::write_atomic_no_follow(&lock_path(path), &bytes)
}

/// Remove this process's lock on the design at `path`; another app's lock is left alone.
pub fn remove(path: &Path) {
    if read(path).is_some_and(|l| l.is_mine()) {
        let _ = std::fs::remove_file(lock_path(path));
    }
}

#[cfg(test)]
#[path = "design_lock_tests.rs"]
mod tests;
