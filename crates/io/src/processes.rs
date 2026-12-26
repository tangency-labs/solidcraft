//! The programs running on this computer, and asking one of them to end: what the in-app updater
//! needs to find SolidCraft's own background programs (MCP servers that AI apps keep running)
//! before it replaces the files they run from (#33082, #30745, #22835).
//!
//! The browser build has no processes to list: there everything here finds nothing and does nothing.

use std::ffi::OsString;
use std::path::PathBuf;

/// One running program, as the system lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// The process that started it, when the system says.
    pub parent: Option<u32>,
    /// Its program file, when the system tells (it may not for another user's programs).
    pub exe: Option<PathBuf>,
    /// Its command line, the program first.
    pub args: Vec<OsString>,
    /// The program's name as the system lists it (`Claude`, `Cursor.exe`).
    pub name: String,
    /// When it started (seconds since 1970, 0 when the system doesn't say): with the id, which
    /// the system gives again to a later program, it names this one ([`crate::at_work`]).
    pub started: u64,
}

/// Every program the system lets this user see.
#[cfg(not(target_arch = "wasm32"))]
pub fn list() -> Vec<Process> {
    use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};
    let Ok(mut system) = System::new() else { return Vec::new() };
    let what = ProcessRefreshKind::nothing().with_exe(UpdateKind::Always).with_cmd(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    system
        .processes()
        .values()
        // A zombie has ended and only waits to be collected: it holds no files.
        .filter(|p| p.status() != ProcessStatus::Zombie)
        // On Linux the system lists each thread as well, under its own id with its process's
        // program and command line: one would read as another SolidCraft program.
        .filter(|p| p.thread_kind().is_none())
        .map(|p| Process {
            pid: p.pid().as_u32(),
            parent: p.parent().map(|p| p.as_u32()),
            exe: p.exe().map(PathBuf::from),
            args: p.cmd().to_vec(),
            name: p.name().to_string_lossy().into_owned(),
            started: p.start_time(),
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
pub fn list() -> Vec<Process> {
    Vec::new()
}

/// Whether the process with this id still runs (a zombie does not).
#[cfg(not(target_arch = "wasm32"))]
pub fn running(pid: u32) -> bool {
    matches!(crate::design_lock::process_state(pid), crate::design_lock::ProcessState::Running(_))
}

#[cfg(target_arch = "wasm32")]
pub fn running(_pid: u32) -> bool {
    false
}

/// Ask a program to end, the way the system asks at shutdown: SIGTERM on Unix; on Windows a close
/// request to its windows (`taskkill` without `/F`), which SolidCraft's CLI answers by ending
/// (apps/solidcraft/src/cli_close.rs) and a SolidCraft window answers as its close button does,
/// asking about unsaved designs. False when the request could not be made.
#[cfg(unix)]
pub fn ask_to_end(pid: u32) -> bool {
    signal(pid, sysinfo::Signal::Term)
}

#[cfg(windows)]
pub fn ask_to_end(pid: u32) -> bool {
    use std::os::windows::process::CommandExt as _;
    /// No console window flashes up for `taskkill`.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(not(any(unix, windows)))]
pub fn ask_to_end(_pid: u32) -> bool {
    false
}

/// End a program at once (SIGKILL; TerminateProcess on Windows). Only for programs that hold no
/// one's work: the caller decides which.
#[cfg(not(target_arch = "wasm32"))]
pub fn end(pid: u32) -> bool {
    signal(pid, sysinfo::Signal::Kill)
}

#[cfg(target_arch = "wasm32")]
pub fn end(_pid: u32) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn signal(pid: u32, signal: sysinfo::Signal) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let Ok(mut system) = System::new() else { return false };
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    system.process(pid).and_then(|p| p.kill_with(signal)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_listed_with_its_program() {
        let me = std::process::id();
        let found = list().into_iter().find(|p| p.pid == me);
        let found = found.unwrap_or_else(|| panic!("process {me} is not in the list"));
        let exe = std::env::current_exe().unwrap();
        assert_eq!(found.exe.map(|e| std::fs::canonicalize(e).unwrap()), Some(std::fs::canonicalize(exe).unwrap()));
        assert!(!found.args.is_empty());
        assert!(found.started > 0);
        assert!(running(me));
    }

    /// Threads are not programs: none of this process's own is listed (Linux lists them).
    #[cfg(target_os = "linux")]
    #[test]
    fn threads_are_not_listed_as_programs() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let waiting = std::thread::spawn(move || rx.recv());
        let me = std::process::id();
        // A thread's own status names the process it belongs to (Tgid) under another id.
        let thread_of = |pid: u32| {
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
            let tgid = status.lines().find_map(|l| l.strip_prefix("Tgid:")).and_then(|t| t.trim().parse::<u32>().ok());
            tgid.is_some_and(|tgid| tgid != pid)
        };
        let listed = list();
        assert!(listed.iter().any(|p| p.pid == me));
        let threads: Vec<u32> = listed.iter().map(|p| p.pid).filter(|&pid| thread_of(pid)).collect();
        assert!(threads.is_empty(), "threads listed as programs: {threads:?}");
        tx.send(()).unwrap();
        waiting.join().unwrap().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn asking_a_program_to_end_ends_it() {
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        assert!(ask_to_end(child.id()));
        let status = child.wait().unwrap();
        use std::os::unix::process::ExitStatusExt as _;
        assert_eq!(status.signal(), Some(15), "{status:?}");
    }

    #[test]
    fn ending_a_program_ends_it() {
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd").args(["/C", "ping -n 60 127.0.0.1 > NUL"]).spawn().unwrap()
        } else {
            std::process::Command::new("sleep").arg("60").spawn().unwrap()
        };
        assert!(end(child.id()));
        assert!(!child.wait().unwrap().success());
    }
}
