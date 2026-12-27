//! Whether SolidCraft's background programs are at work: what lets the app, as it quits or
//! updates, end the MCP servers that only wait for their next call, and ask before it stops one
//! that is answering a call.
//!
//! A server (`solidcraft-cli mcp`) keeps a report, `<pid>.json` in the per-user folder [`dir`]:
//! its process id, when it started, how many calls it is answering, and whether it holds work
//! that ending it would lose (a design not saved, a render running). A thread rewrites it when
//! that changes, so the calls themselves never wait for the disk; it is gone when the server
//! ends, and when it can't be brought up to date (a full disk), so it never says idle while the
//! server is not. A program with no report is taken to be at work: a command-line run
//! (`solidcraft-cli run`, `exec`, ...) is at work until it ends, and so is a server from a
//! version that did not report.
//!
//! A report is a reading, and a call may start just after it. So the app never ends a server
//! that reads as idle: it asks it to stop ([`request_stop`], `<pid>.stop` beside the report),
//! and the server decides then, with nothing in between ([`Server::stop_when_idle`]). One that
//! has started a call, or holds work, refuses and goes on.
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
    /// It holds work ending it would lose: a design not saved, a render running.
    #[serde(default)]
    pub holds_work: bool,
}

impl Report {
    /// Waiting for its next call, with nothing to lose: one the app may ask to stop.
    pub fn idle(&self) -> bool {
        self.calls == 0 && !self.holds_work
    }
}

/// What a server tells its report, all plain functions of the process
/// (`solidcraft_mcp_server`'s gate).
#[derive(Clone, Copy)]
pub struct Server {
    /// The calls it is answering now.
    pub calls: fn() -> usize,
    /// Whether it holds work ending it would lose.
    pub holds_work: fn() -> bool,
    /// Agree to stop if idle, in one step with the calls starting (true: it ends now).
    pub stop_when_idle: fn() -> bool,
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

/// Start reporting what `server` does in [`dir`], and answer requests to stop. None when there is
/// nowhere to write: the server then runs as before and counts as at work.
#[cfg(not(target_arch = "wasm32"))]
pub fn report(server: Server) -> Option<Reporting> {
    report_in(dir()?, server, std::time::Duration::from_millis(200), || std::process::exit(0))
}

#[cfg(target_arch = "wasm32")]
pub fn report(_server: Server) -> Option<Reporting> {
    None
}

/// [`report`] into `dir`, looking at `server` every `every`; `end` ends the process once it has
/// agreed to stop (tests end the thread instead).
#[cfg(not(target_arch = "wasm32"))]
fn report_in(dir: PathBuf, server: Server, every: std::time::Duration, end: impl Fn() + Send + 'static) -> Option<Reporting> {
    use std::sync::{Arc, Mutex};
    let pid = std::process::id();
    let started = own_start()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{pid}.json"));
    let stop = dir.join(format!("{pid}.stop"));
    // A request left for an earlier program with this id is not for this one.
    let _ = std::fs::remove_file(&stop);
    let now = move || Report { pid, started, calls: (server.calls)(), holds_work: (server.holds_work)() };
    let mut last = Some(now());
    write(&path, &now()).ok()?;
    let ended = Arc::new(Mutex::new(false));
    let watch = Arc::clone(&ended);
    let at = path.clone();
    let spawned = std::thread::Builder::new().name("at-work report".into()).spawn(move || {
        loop {
            std::thread::sleep(every);
            let Ok(ended) = watch.lock() else { return };
            if *ended {
                return;
            }
            if stop.exists() {
                let _ = std::fs::remove_file(&stop);
                if (server.stop_when_idle)() {
                    let _ = std::fs::remove_file(&at);
                    end();
                    return;
                }
            }
            let report = now();
            if last != Some(report) {
                if write(&at, &report).is_ok() {
                    last = Some(report);
                } else {
                    // A report that can't be brought up to date must not go on saying idle:
                    // without one the server counts as at work. The next look writes it again.
                    let _ = std::fs::remove_file(&at);
                    last = None;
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

/// Ask the server `pid` to stop if it is idle ([`Server::stop_when_idle`]); it decides within a
/// fraction of a second. False when the request could not be left.
pub fn request_stop(pid: u32) -> bool {
    dir().is_some_and(|d| std::fs::write(d.join(format!("{pid}.stop")), b"").is_ok())
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Reporting {
    fn drop(&mut self) {
        let mut ended = self.ended.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *ended = true;
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("stop"));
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
    let text = solidcraft_doc::json_layout::to_compact_bytes(report).map_err(std::io::Error::other)?;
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
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        // A request to stop that nobody took: the program ended, or never reported.
        if let Some(pid) = name.strip_suffix(".stop").and_then(|n| n.parse::<u32>().ok()) {
            if !running(pid) {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        let Some(pid) = name.strip_suffix(".json").and_then(|n| n.parse::<u32>().ok()) else {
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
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

    /// The one server these tests run: its state is the process's, as the real gate's is.
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static HOLDS: AtomicBool = AtomicBool::new(false);
    /// The tests that drive that server, one at a time.
    static ONE_SERVER: Mutex<()> = Mutex::new(());

    fn server() -> Server {
        Server {
            calls: || CALLS.load(Ordering::SeqCst),
            holds_work: || HOLDS.load(Ordering::SeqCst),
            stop_when_idle: || CALLS.load(Ordering::SeqCst) == 0 && !HOLDS.load(Ordering::SeqCst),
        }
    }

    fn mine(dir: &std::path::Path) -> Option<Report> {
        read_in(dir, &|_| true).into_iter().find(|r| r.pid == std::process::id())
    }

    #[test]
    fn a_server_reports_its_calls_and_its_work_until_it_ends() {
        let _one = ONE_SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        CALLS.store(0, Ordering::SeqCst);
        HOLDS.store(false, Ordering::SeqCst);
        let dir = tempfile::tempdir().unwrap();
        let reporting = report_in(dir.path().to_path_buf(), server(), Duration::from_millis(5), || {}).unwrap();
        let found = mine(dir.path()).expect("the report is there at once");
        assert!(found.idle(), "a server waiting for its next call with nothing held is idle: {found:?}");
        let me = crate::processes::list().into_iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(found.of(&me), "the report names this process: {found:?} {me:?}");
        CALLS.store(2, Ordering::SeqCst);
        assert!(eventually(|| mine(dir.path()).is_some_and(|r| r.calls == 2 && !r.idle())), "two calls under way");
        CALLS.store(0, Ordering::SeqCst);
        HOLDS.store(true, Ordering::SeqCst);
        assert!(eventually(|| mine(dir.path()).is_some_and(|r| r.calls == 0 && r.holds_work && !r.idle())), "a design not saved");
        HOLDS.store(false, Ordering::SeqCst);
        assert!(eventually(|| mine(dir.path()).is_some_and(|r| r.idle())), "idle again");
        drop(reporting);
        assert!(read_in(dir.path(), &|_| true).is_empty(), "the report goes with the server");
        // Its thread writes nothing more after that.
        CALLS.store(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        assert!(read_in(dir.path(), &|_| true).is_empty());
    }

    #[test]
    fn a_server_asked_to_stop_stops_only_when_idle() {
        let _one = ONE_SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let ended = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ended);
        let stop = dir.path().join(format!("{}.stop", std::process::id()));
        // A request left for an earlier program with this id is dropped at the start.
        std::fs::write(&stop, b"").unwrap();
        CALLS.store(1, Ordering::SeqCst);
        HOLDS.store(false, Ordering::SeqCst);
        let reporting = report_in(dir.path().to_path_buf(), server(), Duration::from_millis(5), move || flag.store(true, Ordering::SeqCst)).unwrap();
        assert!(!stop.exists());
        // Answering a call: the request is taken and refused.
        std::fs::write(&stop, b"").unwrap();
        assert!(eventually(|| !stop.exists()));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!ended.load(Ordering::SeqCst), "a server answering a call goes on");
        // Holding a design not saved: refused too.
        CALLS.store(0, Ordering::SeqCst);
        HOLDS.store(true, Ordering::SeqCst);
        std::fs::write(&stop, b"").unwrap();
        assert!(eventually(|| !stop.exists()));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!ended.load(Ordering::SeqCst), "a server holding work goes on");
        // Idle: it stops, and its report goes with it.
        HOLDS.store(false, Ordering::SeqCst);
        std::fs::write(&stop, b"").unwrap();
        assert!(eventually(|| ended.load(Ordering::SeqCst)), "an idle server stops");
        assert!(mine(dir.path()).is_none());
        drop(reporting);
    }

    #[test]
    fn a_report_that_cant_be_brought_up_to_date_is_removed() {
        let _one = ONE_SERVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        CALLS.store(0, Ordering::SeqCst);
        HOLDS.store(false, Ordering::SeqCst);
        let dir = tempfile::tempdir().unwrap();
        let reporting = report_in(dir.path().to_path_buf(), server(), Duration::from_millis(5), || {}).unwrap();
        assert!(mine(dir.path()).is_some_and(|r| r.idle()));
        // The next write can't be made (a folder stands where its file goes, as a full disk
        // would refuse it): the idle report must not stay.
        let part = dir.path().join(format!("{}.json.part", std::process::id()));
        std::fs::create_dir(&part).unwrap();
        CALLS.store(1, Ordering::SeqCst);
        assert!(eventually(|| mine(dir.path()).is_none()), "no report: the server counts as at work");
        // Once writing works again, the report comes back.
        std::fs::remove_dir(&part).unwrap();
        assert!(eventually(|| mine(dir.path()).is_some_and(|r| r.calls == 1)));
        CALLS.store(0, Ordering::SeqCst);
        drop(reporting);
    }

    #[test]
    fn reports_of_programs_that_ended_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        for pid in [11, 12] {
            write(&dir.path().join(format!("{pid}.json")), &Report { pid, started: 100, calls: 0, holds_work: false }).unwrap();
        }
        std::fs::write(dir.path().join("11.stop"), b"").unwrap();
        let reports = read_in(dir.path(), &|pid| pid == 12);
        assert_eq!(reports, [Report { pid: 12, started: 100, calls: 0, holds_work: false }]);
        assert!(!dir.path().join("11.json").exists());
        assert!(!dir.path().join("11.stop").exists(), "nobody will take a request to a program that ended");
        assert!(dir.path().join("12.json").exists());
    }

    #[test]
    fn a_report_names_one_program_only() {
        let dir = tempfile::tempdir().unwrap();
        // Under another id's name, unreadable, or not a report at all: none of them counts.
        write(&dir.path().join("21.json"), &Report { pid: 22, started: 100, calls: 0, holds_work: false }).unwrap();
        std::fs::write(dir.path().join("23.json"), b"{not json").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"hello").unwrap();
        std::fs::write(dir.path().join("24.json"), vec![b' '; 10_000]).unwrap();
        assert!(read_in(dir.path(), &|_| true).is_empty());
        // A later program given the same id is not the one that reported, and neither is one
        // whose start the system doesn't tell.
        let report = Report { pid: 30, started: 100, calls: 0, holds_work: false };
        assert!(report.of(&process(30, 100)));
        assert!(!report.of(&process(30, 160)));
        assert!(!report.of(&process(31, 100)));
        assert!(!Report { pid: 30, started: 0, calls: 0, holds_work: false }.of(&process(30, 0)));
    }
}
