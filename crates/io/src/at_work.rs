//! Whether SolidCraft's background programs are at work: what lets the app, as it quits or
//! updates, end the MCP servers that only wait for their next call, and ask before it stops one
//! that is answering a call.
//!
//! A server (`solidcraft-cli mcp`) keeps a report, `<pid>.json` in the per-user folder [`dir`]:
//! its process id, when it started, and how many calls it is answering. A thread rewrites it
//! when that number changes, so the calls themselves never wait for the disk; it is gone when
//! the server ends. A program with no report is taken to be at work: a command-line run
//! (`solidcraft-cli run`, `exec`, ...) is at work until it ends, and so is a server from a
//! version that did not report.
//!
//! A report names its program by id and start time together: a server that was ended at once
//! leaves its report behind, and the system may give its id to a later program, which must not
//! read as an idle server.
//!
//! The browser build has no background programs: there nothing is written or read.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The folder's name under the per-user cache folder.
const FOLDER: &str = "at-work";

/// The largest report read; one is about 50 bytes.
const MAX_REPORT: u64 = 4096;

/// What a server reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub pid: u32,
    /// When it started, as the system lists it ([`crate::processes::Process::started`]).
    pub started: u64,
    /// The calls it is answering now: 0 when it waits for the next one.
    pub calls: usize,
}

impl Report {
    /// Whether this is the report of `process`, not of an earlier program that had its id.
    pub fn of(&self, process: &crate::processes::Process) -> bool {
        self.pid == process.pid && self.started != 0 && self.started == process.started
    }
}

/// The reports' folder: `at-work` in SolidCraft's per-user cache folder (`%LOCALAPPDATA%\SolidCraft`,
/// `~/Library/Caches/SolidCraft`, or `$XDG_CACHE_HOME/solidcraft`), as `solidcraft_engine::recovery::cache_dir` has it.
pub fn dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty()).map(PathBuf::from);
    let cache = if cfg!(windows) {
        env("LOCALAPPDATA")?.join("SolidCraft")
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Caches/SolidCraft")
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))?.join("solidcraft")
    };
    Some(cache.join(FOLDER))
}

/// A server's report, kept while this lives; dropping it removes the report.
#[cfg(not(target_arch = "wasm32"))]
pub struct Reporting {
    path: PathBuf,
    /// Set when dropped; the lock also keeps a write from coming after the removal.
    ended: std::sync::Arc<std::sync::Mutex<bool>>,
}

#[cfg(target_arch = "wasm32")]
pub struct Reporting;

/// Start reporting `calls` (the calls this server is answering) in [`dir`]. None when there is
/// nowhere to write: the server then runs as before and counts as at work.
#[cfg(not(target_arch = "wasm32"))]
pub fn report(calls: impl Fn() -> usize + Send + 'static) -> Option<Reporting> {
    report_in(dir()?, calls, std::time::Duration::from_millis(200))
}

#[cfg(target_arch = "wasm32")]
pub fn report(_calls: impl Fn() -> usize + Send + 'static) -> Option<Reporting> {
    None
}

/// [`report`] into `dir`, looking at `calls` every `every`.
#[cfg(not(target_arch = "wasm32"))]
fn report_in(dir: PathBuf, calls: impl Fn() -> usize + Send + 'static, every: std::time::Duration) -> Option<Reporting> {
    use std::sync::{Arc, Mutex};
    let pid = std::process::id();
    let started = own_start()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{pid}.json"));
    let mut last = calls();
    write(&path, &Report { pid, started, calls: last }).ok()?;
    let ended = Arc::new(Mutex::new(false));
    let watch = Arc::clone(&ended);
    let at = path.clone();
    let spawned = std::thread::Builder::new().name("at-work report".into()).spawn(move || {
        loop {
            std::thread::sleep(every);
            let now = calls();
            let Ok(ended) = watch.lock() else { return };
            if *ended {
                return;
            }
            if now != last {
                // A report that can't be written leaves the last one: at worst an idle server
                // reads as at work, which only means it is asked about.
                if write(&at, &Report { pid, started, calls: now }).is_ok() {
                    last = now;
                }
            }
        }
    });
    if spawned.is_err() {
        // Without the thread the report would say idle while calls run.
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(Reporting { path, ended })
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Reporting {
    fn drop(&mut self) {
        let mut ended = self.ended.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *ended = true;
        let _ = std::fs::remove_file(&self.path);
    }
}

/// When this process started, as [`crate::processes::list`] lists it.
#[cfg(not(target_arch = "wasm32"))]
fn own_start() -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut system = System::new().ok()?;
    let pid = Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    system.process(pid).map(sysinfo::Process::start_time).filter(|&t| t != 0)
}

/// Write `report` whole: to a file beside it, then renamed over it, so a reader never sees half.
#[cfg(not(target_arch = "wasm32"))]
fn write(path: &std::path::Path, report: &Report) -> std::io::Result<()> {
    let text = serde_json::to_vec(report).map_err(std::io::Error::other)?;
    let temp = path.with_extension("json.part");
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path)
}

/// The reports in [`dir`]. Those of programs that no longer run are removed on the way.
pub fn read() -> Vec<Report> {
    dir().map(|d| read_in(&d, &crate::processes::running)).unwrap_or_default()
}

/// The reports in `dir`; `running` says whether a process id still runs.
fn read_in(dir: &std::path::Path, running: &dyn Fn(u32) -> bool) -> Vec<Report> {
    use std::io::Read as _;
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut reports = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(pid) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".json")).and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        if !running(pid) {
            // Ended without removing it (it was ended at once, or crashed).
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let mut bytes = Vec::new();
        let Ok(file) = std::fs::File::open(&path) else { continue };
        if file.take(MAX_REPORT).read_to_end(&mut bytes).is_err() {
            continue;
        }
        // A report under another program's name is nobody's.
        if let Ok(report) = serde_json::from_slice::<Report>(&bytes)
            && report.pid == pid
        {
            reports.push(report);
        }
    }
    reports
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn process(pid: u32, started: u64) -> crate::processes::Process {
        crate::processes::Process { pid, parent: None, exe: None, args: Vec::new(), name: String::new(), started }
    }

    /// Wait up to ten seconds for `ok`.
    fn eventually(ok: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if ok() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ok()
    }

    #[test]
    fn a_server_reports_its_calls_until_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let source = Arc::clone(&calls);
        let reporting = report_in(dir.path().to_path_buf(), move || source.load(Ordering::SeqCst), Duration::from_millis(5)).unwrap();
        let mine = |reports: &[Report]| reports.iter().find(|r| r.pid == std::process::id()).copied();
        let found = mine(&read_in(dir.path(), &|_| true)).expect("the report is there at once");
        assert_eq!(found.calls, 0, "a server waiting for its next call is idle");
        let me = crate::processes::list().into_iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(found.of(&me), "the report names this process: {found:?} {me:?}");
        calls.store(2, Ordering::SeqCst);
        assert!(eventually(|| mine(&read_in(dir.path(), &|_| true)).is_some_and(|r| r.calls == 2)), "two calls under way");
        calls.store(0, Ordering::SeqCst);
        assert!(eventually(|| mine(&read_in(dir.path(), &|_| true)).is_some_and(|r| r.calls == 0)), "idle again");
        drop(reporting);
        assert!(read_in(dir.path(), &|_| true).is_empty(), "the report goes with the server");
        // Its thread writes nothing more after that.
        calls.store(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        assert!(read_in(dir.path(), &|_| true).is_empty());
    }

    #[test]
    fn reports_of_programs_that_ended_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        for pid in [11, 12] {
            write(&dir.path().join(format!("{pid}.json")), &Report { pid, started: 100, calls: 0 }).unwrap();
        }
        let reports = read_in(dir.path(), &|pid| pid == 12);
        assert_eq!(reports, [Report { pid: 12, started: 100, calls: 0 }]);
        assert!(!dir.path().join("11.json").exists());
        assert!(dir.path().join("12.json").exists());
    }

    #[test]
    fn a_report_names_one_program_only() {
        let dir = tempfile::tempdir().unwrap();
        // Under another id's name, unreadable, or not a report at all: none of them counts.
        write(&dir.path().join("21.json"), &Report { pid: 22, started: 100, calls: 0 }).unwrap();
        std::fs::write(dir.path().join("23.json"), b"{not json").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"hello").unwrap();
        std::fs::write(dir.path().join("24.json"), vec![b' '; 10_000]).unwrap();
        assert!(read_in(dir.path(), &|_| true).is_empty());
        // A later program given the same id is not the one that reported, and neither is one
        // whose start the system doesn't tell.
        let report = Report { pid: 30, started: 100, calls: 0 };
        assert!(report.of(&process(30, 100)));
        assert!(!report.of(&process(30, 160)));
        assert!(!report.of(&process(31, 100)));
        assert!(!Report { pid: 30, started: 0, calls: 0 }.of(&process(30, 0)));
    }
}
