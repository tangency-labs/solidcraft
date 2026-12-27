//! The app's log on disk: what SolidCraft's crates log at info and above, and other crates'
//! warnings, one line each, in `<data folder>/logs/solidcraft.log`. Each start moves the last
//! run's log to `solidcraft.previous.log`, and that one's to `solidcraft.previous.2.log`, keeping
//! [`KEEP`] earlier runs within [`MAX_KEPT_BYTES`] (a log another window still has open is never
//! deleted, so a few more may stay while several windows run): a report sent after a crash still
//! has the lines of the run that crashed, even after a few more starts that failed too. A problem report attaches
//! the end of the log ([`tail`]); a crash report's, the end of the crashed run's own ([`run_tail_in`]),
//! which each log names on its first line ([`run_header`]).
//!
//! Only the desktop app installs it ([`install`]); tests, the CLI and the web build never do,
//! and [`tail`] then has nothing to read.

use solidcraft_engine::geom::SliceSort as _;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use log::{Level, LevelFilter, Log, Metadata, Record};

/// This run's log.
pub const FILE: &str = "solidcraft.log";
/// The run before's.
pub const PREVIOUS: &str = "solidcraft.previous.log";
/// Earlier runs' logs kept, [`PREVIOUS`] included (`solidcraft.previous.<n>.log` for n ≥ 2).
pub const KEEP: usize = 5;
/// Bytes the logs older than [`PREVIOUS`] may take together: the oldest go first.
pub const MAX_KEPT_BYTES: u64 = 8 << 20;
/// The first line of each run's log says which run it is ([`run_header`]).
const RUN_HEADER: &str = "SolidCraft log of process ";
/// A log stops growing at this size; the line that reaches it says so.
const MAX_BYTES: u64 = 4 << 20;
/// The longest line written.
const MAX_LINE: usize = 4000;
/// Said between the run before's lines and this run's in [`tail`].
pub const RUN_MARK: &str = "--- the run before ---";

/// The log's folder, once installed.
static DIR: OnceLock<PathBuf> = OnceLock::new();

struct FileLog {
    file: Mutex<Option<File>>,
    written: AtomicU64,
}

fn ours(target: &str) -> bool {
    target.starts_with("solidcraft") || target.starts_with("craft_plugin_wasm")
}

impl Log for FileLog {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= if ours(m.target()) { Level::Info } else { Level::Warn }
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut line = format!("{} [{} {}] {}", solidcraft_engine::crash::utc(secs), r.level().as_str().to_ascii_lowercase(), r.target(), r.args());
        if line.len() > MAX_LINE {
            let mut end = MAX_LINE;
            while !line.is_char_boundary(end) {
                end = end.saturating_sub(1);
            }
            line.truncate(end);
            line.push('…');
        }
        // One line per record: a message with line breaks stays one line of the log.
        let mut line = line.replace(['\r', '\n'], " ⏎ ");
        line.push('\n');
        let Ok(mut file) = self.file.lock() else { return };
        let Some(f) = file.as_mut() else { return };
        let before = self.written.fetch_add(line.len() as u64, Ordering::Relaxed);
        if before >= MAX_BYTES {
            return;
        }
        if before + line.len() as u64 >= MAX_BYTES {
            line.push_str("[the log is full; later lines are not kept]\n");
        }
        let _ = f.write_all(line.as_bytes());
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock()
            && let Some(f) = file.as_mut()
        {
            let _ = f.flush();
        }
    }
}

/// The log an earlier run wrote: `1` is [`PREVIOUS`], the run before this one.
pub fn previous_name(n: usize) -> String {
    if n <= 1 { PREVIOUS.to_string() } else { format!("solidcraft.previous.{n}.log") }
}

/// The lock file that keeps two starts from moving the logs at once.
const LOCK: &str = "rotate.lock";
/// Where an earlier log waits while the others are renumbered (`solidcraft.rotating.<k>.log`).
const ROTATING: &str = "solidcraft.rotating.";

/// The files `<prefix><n>.log` in `dir`, by their number. Read from the folder, so however many logs
/// the windows still running hold, all are found.
fn numbered(dir: &Path, prefix: &str) -> Vec<(usize, PathBuf)> {
    let mut found: Vec<(usize, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_str()?.strip_prefix(prefix)?.strip_suffix(".log")?.parse().ok()?;
            e.path().is_file().then(|| (n, e.path()))
        })
        .collect();
    found.sort_erased();
    found
}

/// The earlier runs' logs in `dir`, newest first: [`PREVIOUS`], then `solidcraft.previous.<n>.log`.
fn previous_logs(dir: &Path) -> Vec<(usize, PathBuf)> {
    let first = dir.join(PREVIOUS);
    let newest = first.is_file().then_some((1, first));
    newest.into_iter().chain(numbered(dir, "solidcraft.previous.").into_iter().filter(|(n, _)| *n >= 2)).collect()
}

/// An earlier run's log, as [`files_to_drop`] reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kept {
    pub size: u64,
    /// Another process still has it open (a window that goes on writing to it).
    pub held: bool,
}

/// Which of `kept`, the logs newest first (the first is the log being moved to [`PREVIOUS`], which
/// is never deleted), to delete: of the logs that are not held, the oldest until [`KEEP`] are left,
/// then the oldest of them past `max_bytes` for those older than the first. A held log is never
/// deleted and counts for neither: with every earlier log held, all of them stay.
pub fn files_to_drop(kept: &[Kept], keep: usize, max_bytes: u64) -> Vec<usize> {
    let mut drop: Vec<usize> = Vec::new();
    let mut over = kept.iter().filter(|k| !k.held).count().saturating_sub(keep);
    for (i, k) in kept.iter().enumerate().rev() {
        if over == 0 {
            break;
        }
        if !k.held && i > 0 {
            drop.push(i);
            over -= 1;
        }
    }
    let mut total = 0u64;
    for (i, k) in kept.iter().enumerate().skip(1) {
        if k.held || drop.contains(&i) {
            continue;
        }
        total = total.saturating_add(k.size);
        if total > max_bytes {
            drop.push(i);
        }
    }
    drop
}

/// Held while a start moves the logs and opens its own, so that two starts at once neither move
/// the same file twice nor open the same `solidcraft.log`: an exclusive lock on `rotate.lock`.
/// When it cannot be had (another start holds it for long, or the file cannot be made) the start
/// goes on without it: a window always has a log.
pub struct RotateLock(Option<File>);

impl RotateLock {
    /// Waits for the lock up to two seconds.
    pub fn take(dir: &Path) -> Self {
        Self::take_within(dir, std::time::Duration::from_secs(2))
    }

    pub(crate) fn take_within(dir: &Path, wait: std::time::Duration) -> Self {
        // Read and write, not append: Windows locks no file opened for appending only.
        let Ok(file) = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(LOCK)) else {
            return Self(None);
        };
        let pause = std::time::Duration::from_millis(20);
        let mut waited = std::time::Duration::ZERO;
        loop {
            match file.try_lock() {
                Ok(()) => return Self(Some(file)),
                Err(fs::TryLockError::WouldBlock) if waited < wait => {
                    std::thread::sleep(pause);
                    waited += pause;
                }
                Err(_) => return Self(None),
            }
        }
    }

    /// Whether the lock is held.
    pub fn held(&self) -> bool {
        self.0.is_some()
    }
}

/// Logs a start was moving when it stopped (`solidcraft.rotating.<k>.log`) go back after the earlier
/// logs still in place, in their own order: [`rotate`] takes the oldest away first and puts the
/// newest back first, so those left are older than all the logs in place.
fn rescue_interrupted(dir: &Path) {
    let after = previous_logs(dir).last().map_or(0, |(n, _)| *n);
    for (i, (_, stray)) in numbered(dir, ROTATING).into_iter().enumerate() {
        let _ = fs::rename(stray, dir.join(previous_name(after + 1 + i)));
    }
}

/// Move each earlier run's log one place older, this run's last one to [`PREVIOUS`], and drop
/// the oldest ([`files_to_drop`]). A log another window still has open (`held_by_another_process`)
/// is never deleted, and [`FILE`] is never probed: it is moved even while a window writes to it,
/// which goes on writing to the moved file, one file for each window, so a report finds each
/// run's own lines.
pub fn rotate(dir: &Path) {
    rescue_interrupted(dir);
    let path = dir.join(FILE);
    if !path.is_file() {
        return;
    }
    let found = previous_logs(dir);
    // The log being moved is the newest: it counts as one of the logs kept, and never goes.
    let moving = Kept { size: fs::metadata(&path).map_or(0, |m| m.len()), held: false };
    let kept: Vec<Kept> = std::iter::once(moving)
        .chain(found.iter().map(|(_, p)| Kept { size: fs::metadata(p).map_or(0, |m| m.len()), held: held_by_another_process(p) }))
        .collect();
    let drop = files_to_drop(&kept, KEEP, MAX_KEPT_BYTES);
    let mut survivors: Vec<&PathBuf> = Vec::new();
    for (k, (_, p)) in found.iter().enumerate() {
        if drop.contains(&(k + 1)) {
            let _ = fs::remove_file(p);
        } else {
            survivors.push(p);
        }
    }
    // Each survivor to the place after its own (two steps: no log is written over another). The
    // oldest goes away first and the newest comes back first, for `rescue_interrupted`.
    let temps: Vec<PathBuf> = (0..survivors.len()).map(|k| dir.join(format!("{ROTATING}{k}.log"))).collect();
    let mut moved: Vec<bool> = survivors.iter().zip(&temps).rev().map(|(from, to)| fs::rename(from, to).is_ok()).collect();
    moved.reverse();
    for (k, ((from, temp), moved)) in survivors.iter().zip(&temps).zip(&moved).enumerate() {
        let to = dir.join(previous_name(k + 2));
        // Not placed: back to its own place, unless a newer one took it. It then waits under its
        // temporary name for the next start (`rescue_interrupted`).
        if *moved && (to.exists() || fs::rename(temp, &to).is_err()) && !from.exists() {
            let _ = fs::rename(temp, from);
        }
    }
    let first = dir.join(PREVIOUS);
    if !first.exists() {
        let _ = fs::rename(&path, first);
    }
}

/// Whether another process has `path`, one of the earlier logs, open. Windows lets a file be
/// renamed under a process that has it open, so a window that holds it is found by asking for it
/// with no sharing, which fails while any process holds it. The other systems have a window lock
/// its log while it runs ([`open_for_run`]) and look for that lock. A window of an earlier
/// version, which holds no lock there, is not found.
#[cfg(windows)]
fn held_by_another_process(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    /// `ERROR_SHARING_VIOLATION`.
    const SHARING_VIOLATION: i32 = 32;
    OpenOptions::new().read(true).share_mode(0).open(path).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

#[cfg(not(windows))]
fn held_by_another_process(path: &Path) -> bool {
    let Ok(file) = OpenOptions::new().append(true).open(path) else { return false };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
}

/// The run's log file, opened for adding to; on systems other than Windows also locked (shared)
/// for as long as the file is open, so that a later start can tell the log is in use.
pub(crate) fn open_for_run(path: &Path) -> std::io::Result<File> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    #[cfg(not(windows))]
    let _ = file.try_lock_shared();
    Ok(file)
}

/// The line each run's log starts with: its process and when it started, which a crash report
/// records too (`run`), so a report finds the crashed run's own lines ([`run_tail_in`]).
pub fn run_header(pid: u32, start: &str) -> String {
    format!("{RUN_HEADER}{pid}, started {start}")
}

/// Start the log in `dir`: last run's log becomes [`PREVIOUS`] ([`rotate`]), and this run writes
/// [`FILE`], starting with [`run_header`]. Returns the file, or `None` when it could not be made or
/// a logger was already installed.
pub fn install(dir: &Path) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let path = dir.join(FILE);
    // Until this run's log is open: another start cannot move it or open the same file.
    let _lock = RotateLock::take(dir);
    rotate(dir);
    let mut file = open_for_run(&path).ok()?;
    // The crash journal's start, to the second (`crash::install` runs just after this).
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let _ = writeln!(file, "{}", run_header(std::process::id(), &solidcraft_engine::crash::utc(secs)));
    let written = file.metadata().map_or(0, |m| m.len());
    let logger = FileLog { file: Mutex::new(Some(file)), written: AtomicU64::new(written) };
    log::set_boxed_logger(Box::new(logger)).ok()?;
    log::set_max_level(LevelFilter::Info);
    let _ = DIR.set(dir.to_path_buf());
    Some(path)
}

/// The installed log's folder.
pub fn dir() -> Option<&'static Path> {
    DIR.get().map(PathBuf::as_path)
}

/// The last whole lines of `path`, at most `max_bytes` read from its end.
fn last_lines(path: &Path, max_bytes: u64) -> Vec<String> {
    let Ok(mut f) = File::open(path) else { return Vec::new() };
    let len = f.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(max_bytes);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if f.take(max_bytes).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    // Started inside a line: that part of it goes.
    if from > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    lines.retain(|l| !l.trim().is_empty());
    lines
}

/// The last `max_lines` lines of the log in `dir`, at most `max_bytes` of them: this run's, and
/// when it has fewer, the end of the run before's first, after it [`RUN_MARK`].
pub fn tail_in(dir: &Path, max_lines: usize, max_bytes: u64) -> Vec<String> {
    let mut lines = last_lines(&dir.join(FILE), max_bytes);
    let n = lines.len();
    lines.drain(..n.saturating_sub(max_lines));
    let used: u64 = lines.iter().map(|l| l.len() as u64 + 1).sum();
    let (room_lines, room_bytes) = (max_lines.saturating_sub(lines.len() + 1), max_bytes.saturating_sub(used + RUN_MARK.len() as u64 + 1));
    if room_lines > 0 && room_bytes > 0 {
        let mut before = last_lines(&dir.join(PREVIOUS), room_bytes);
        let n = before.len();
        before.drain(..n.saturating_sub(room_lines));
        if !before.is_empty() {
            before.push(RUN_MARK.to_string());
            before.append(&mut lines);
            lines = before;
        }
    }
    lines
}

/// The last `max_lines` lines, at most `max_bytes`, that the run of process `pid` started at
/// `start` (a crash report's `run`) wrote, from whichever of the kept logs holds them: this run's
/// or one of the earlier ones kept ([`KEEP`], or more while windows hold theirs). The run is found by its [`run_header`]; one started within a
/// few minutes of `start` counts (the log starts a moment before the crash journal). None when no
/// kept log has it.
pub fn run_tail_in(dir: &Path, pid: u32, start: &str, max_lines: usize, max_bytes: u64) -> Option<Vec<String>> {
    let want = parse_utc(start)?;
    let head = format!("{RUN_HEADER}{pid}, started ");
    let files = std::iter::once(dir.join(FILE)).chain(previous_logs(dir).into_iter().map(|(_, path)| path));
    for path in files {
        let Ok(f) = File::open(path) else { continue };
        let mut text = String::new();
        if f.take(MAX_BYTES + (64 << 10)).read_to_string(&mut text).is_err() {
            continue;
        }
        let mut found = false;
        let mut out: Vec<&str> = Vec::new();
        for line in text.lines() {
            if line.strip_prefix(&head).and_then(parse_utc).is_some_and(|at| at.abs_diff(want) <= 300) {
                found = true;
                out.clear();
                continue;
            }
            if found {
                if line.starts_with(RUN_HEADER) {
                    break;
                }
                if !line.trim().is_empty() {
                    out.push(line);
                }
            }
        }
        if !found {
            continue;
        }
        let mut kept: Vec<String> = Vec::new();
        let mut bytes = 0u64;
        for line in out.iter().rev().take(max_lines) {
            bytes += line.len() as u64 + 1;
            if bytes > max_bytes {
                break;
            }
            kept.push((*line).to_string());
        }
        kept.reverse();
        return Some(kept);
    }
    None
}

/// Seconds since 1970 of a UTC time as `crash::utc` writes it (`2026-11-27T22:37:48Z`).
fn parse_utc(s: &str) -> Option<u64> {
    let s = s.trim().strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.splitn(3, '-').map(str::parse::<i64>);
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let mut t = time.splitn(3, ':').map(str::parse::<i64>);
    let (h, min, sec) = (t.next()?.ok()?, t.next()?.ok()?, t.next()?.ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h > 23 || min > 59 || sec > 60 {
        return None;
    }
    // Days from 1970 (Howard Hinnant's days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 + sec).ok()
}

/// [`tail_in`] the installed log; nothing when there is none.
pub fn tail(max_lines: usize, max_bytes: u64) -> Vec<String> {
    dir().map(|d| tail_in(d, max_lines, max_bytes)).unwrap_or_default()
}
