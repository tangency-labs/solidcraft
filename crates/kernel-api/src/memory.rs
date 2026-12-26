//! Shared host-memory snapshot types, probe registration, and thread-local test overrides.

use std::cell::Cell;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Point-in-time memory reading from the host OS.
///
/// On Windows, `commit_used_bytes` and `commit_limit_bytes` reflect system commit charge and
/// commit limit directly, or this process's own when its limit is smaller (even when no pagefile is
/// configured, where remaining commit headroom, the limit less the charge, bounds new allocations
/// ahead of `ram_available_bytes`), and
/// `process_private_bytes` records the application's own private commit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMemory {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_available_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_used_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_limit_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_private_bytes: Option<u64>,
}

impl HostMemory {
    /// Remaining system commit headroom (`commit_limit - commit_used`), when both are known.
    pub fn commit_available_bytes(self) -> Option<u64> {
        Some(self.commit_limit_bytes?.saturating_sub(self.commit_used_bytes?))
    }

    /// Bytes of memory headroom currently available for new allocations.
    ///
    /// When both physical RAM and commit headroom are known, returns their minimum so a
    /// saturated Windows commit limit bounds allocations even without a pagefile.
    pub fn available_bytes(self) -> Option<u64> {
        match (self.ram_available_bytes, self.commit_available_bytes()) {
            (Some(ram), Some(commit)) => Some(ram.min(commit)),
            (Some(ram), None) => Some(ram),
            (None, Some(commit)) => Some(commit),
            (None, None) => None,
        }
    }
}

static HOST_PROBE: OnceLock<fn() -> Option<HostMemory>> = OnceLock::new();

thread_local! {
    static HOST_OVERRIDE: Cell<Option<Option<HostMemory>>> = const { Cell::new(None) };
}

/// Register the host OS memory probe once at startup (used on Windows to read commit charge,
/// commit limit, and process private commit).
pub fn set_host_memory_probe(probe: fn() -> Option<HostMemory>) {
    let _ = HOST_PROBE.set(probe);
}

/// Read the current [`HostMemory`] from the thread-local test override (if active) or the
/// registered host probe (`None` when neither is set).
pub fn probe_host_memory() -> Option<HostMemory> {
    if let Some(forced) = HOST_OVERRIDE.with(Cell::get) {
        return forced;
    }
    HOST_PROBE.get().and_then(|probe| probe())
}

/// Return the active [`HostMemory`] override on this thread (`Some(None)` if forced absent).
pub fn host_memory_override() -> Option<Option<HostMemory>> {
    HOST_OVERRIDE.with(Cell::get)
}

/// Run `f` on the current thread with [`probe_host_memory`] returning `memory`.
#[doc(hidden)]
pub fn with_host_memory_for_test<R>(memory: Option<HostMemory>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Option<HostMemory>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HOST_OVERRIDE.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(HOST_OVERRIDE.with(|slot| slot.replace(Some(memory))));
    f()
}
