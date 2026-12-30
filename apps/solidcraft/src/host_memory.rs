//! Windows host commit-limit and process memory probe.
//!
//! Reads the commit limit, what is left of it and physical RAM with `GlobalMemoryStatusEx`, and this
//! process's private commit (`PrivateUsage`) with `GetProcessMemoryInfo`, through `winsafe`, which
//! has safe functions for them, so systems without a pagefile are measured accurately without
//! polling in a background thread.

use solidcraft_engine::crash::HostMemory;

/// Install the Windows commit probe for kernel headroom checks and crash telemetry.
pub fn install() {
    solidcraft_engine::crash::set_host_memory_probe(sample_app);
}

/// Sample commit charge, commit limit, available physical RAM, and this process's private
/// commit (`PrivateUsage`).
pub fn sample_app() -> Option<HostMemory> {
    let mut host = sample_system()?;
    host.process_private_bytes = sample_process_private_bytes();
    Some(host)
}

/// Sample Windows commit charge, commit limit, and physical RAM without reading this process's
/// private bytes (used by the watchdog monitor when reporting a child exit).
///
/// Windows gives as `ullTotalPageFile` the smaller of the system's commit limit and this process's
/// own (a job object can set one), and as `ullAvailPageFile` what this process can still commit.
/// The charge is their difference: the system's, unless the process has a limit of its own.
pub fn sample_system() -> Option<HostMemory> {
    let status = winsafe::GlobalMemoryStatusEx().ok()?;
    Some(HostMemory {
        ram_available_bytes: Some(status.ullAvailPhys),
        ram_total_bytes: Some(status.ullTotalPhys),
        commit_used_bytes: Some(status.ullTotalPageFile.saturating_sub(status.ullAvailPageFile)),
        commit_limit_bytes: Some(status.ullTotalPageFile),
        process_private_bytes: None,
    })
}

/// Not through `sysinfo`: it lists every process of the computer to read one, which takes
/// milliseconds, and the crash journal asks for this before each command.
fn sample_process_private_bytes() -> Option<u64> {
    let counters = winsafe::HPROCESS::GetCurrentProcess().GetProcessMemoryInfo().ok()?;
    Some(counters.PrivateUsage as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_probe_reports_commit_and_private_bytes() {
        let app = sample_app().expect("GlobalMemoryStatusEx succeeds on Windows");
        assert!(app.commit_limit_bytes.unwrap_or(0) > 0, "{app:?}");
        assert!(app.commit_used_bytes.unwrap_or(0) > 0, "{app:?}");
        assert!(app.commit_used_bytes <= app.commit_limit_bytes, "{app:?}");
        assert!(app.process_private_bytes.unwrap_or(0) > 0, "{app:?}");
        let sys = sample_system().expect("system sample succeeds");
        assert!(sys.commit_limit_bytes.unwrap_or(0) > 0, "{sys:?}");
        assert_eq!(sys.process_private_bytes, None);
    }
}
