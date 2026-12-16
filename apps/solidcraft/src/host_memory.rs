//! Windows host commit-limit and process memory probe.
//!
//! Reads Windows `CommitTotal`, `CommitLimit`, physical RAM, and this process's private commit
//! (`PrivateUsage`) directly through Win32 (`windows-sys`), so systems without a pagefile are
//! measured accurately without allocating or polling in a background thread.
#![allow(unsafe_code)]

use std::mem::size_of;

use solidcraft_engine::crash::HostMemory;
use windows_sys::Win32::System::ProcessStatus::{
    K32GetPerformanceInfo, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// Install the Windows commit probe for kernel headroom checks and crash telemetry.
pub fn install() {
    solidcraft_engine::crash::set_host_memory_probe(sample_app);
}

/// Sample system commit charge, commit limit, available physical RAM, and this process's private
/// commit (`PrivateUsage`).
pub fn sample_app() -> Option<HostMemory> {
    let mut host = sample_system()?;
    host.process_private_bytes = sample_process_private_bytes();
    Some(host)
}

/// Sample system-wide Windows commit charge, commit limit, and physical RAM without reading this
/// process's private bytes (used by the watchdog monitor when reporting a child exit).
pub fn sample_system() -> Option<HostMemory> {
    let mut perf = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
    // SAFETY: `perf.cb` matches the struct size and `perf` is valid for the duration of the call.
    let ok = unsafe { K32GetPerformanceInfo(&mut perf, perf.cb) } != 0;
    if !ok || perf.PageSize == 0 {
        return None;
    }
    let page = perf.PageSize as u64;
    Some(HostMemory {
        ram_available_bytes: Some((perf.PhysicalAvailable as u64).saturating_mul(page)),
        ram_total_bytes: Some((perf.PhysicalTotal as u64).saturating_mul(page)),
        commit_used_bytes: Some((perf.CommitTotal as u64).saturating_mul(page)),
        commit_limit_bytes: Some((perf.CommitLimit as u64).saturating_mul(page)),
        process_private_bytes: None,
    })
}

fn sample_process_private_bytes() -> Option<u64> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    // SAFETY: `GetCurrentProcess()` is a pseudo-handle and `counters.cb` names `PROCESS_MEMORY_COUNTERS_EX`.
    let ok =
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), std::ptr::addr_of_mut!(counters).cast::<PROCESS_MEMORY_COUNTERS>(), counters.cb) } != 0;
    ok.then_some(counters.PrivateUsage as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_probe_reports_commit_and_private_bytes() {
        let app = sample_app().expect("K32GetPerformanceInfo succeeds on Windows");
        assert!(app.commit_limit_bytes.unwrap_or(0) > 0, "{app:?}");
        assert!(app.commit_used_bytes.unwrap_or(0) > 0, "{app:?}");
        assert!(app.process_private_bytes.unwrap_or(0) > 0, "{app:?}");
        let sys = sample_system().expect("system sample succeeds");
        assert!(sys.commit_limit_bytes.unwrap_or(0) > 0, "{sys:?}");
        assert_eq!(sys.process_private_bytes, None);
    }
}
