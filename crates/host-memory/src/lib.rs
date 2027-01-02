//! How much memory this computer has, and how much of it a program can still take, read once for the
//! kernel's checks and the render jobs alike.
//!
//! `sysinfo` reads the figures. In a Linux container (a cgroup with a memory limit) it counts the
//! file cache as memory in use, though the system gives it back as soon as a program needs it:
//! [`cgroup`] adds it to what is free (#33204, #44748).

pub mod cgroup;

/// The computer's memory in bytes, at one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostMemory {
    /// All of the computer's memory; 0 when the system does not tell it.
    pub total: u64,
    /// What programs can still take of it, as the system tells it: file cache counts as free.
    pub available: u64,
    /// What a container's limit leaves this program, file cache counted as free. `None`: no limit.
    pub container: Option<u64>,
}

impl HostMemory {
    /// What this program can still take: the smaller of the computer's and the container's share.
    /// `None` when the system does not tell how much memory it has.
    pub fn headroom(&self) -> Option<u64> {
        (self.total > 0).then(|| self.available.min(self.container.unwrap_or(u64::MAX)))
    }
}

/// Reads the computer's memory now. `None` in the browser, and where the system tells nothing.
pub fn read() -> Option<HostMemory> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut system = sysinfo::System::new().ok()?;
        system.refresh_memory_specifics(sysinfo::MemoryRefreshKind::nothing().with_ram());
        Some(HostMemory { total: system.total_memory(), available: system.available_memory(), container: container(&mut system) })
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

/// What the limits of this program's own group and of every group above it leave: a service's or
/// container's limit can be below the one at the top. Only the program's own entry is refreshed.
#[cfg(target_os = "linux")]
fn container(system: &mut sysinfo::System) -> Option<u64> {
    let pid = sysinfo::Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&[pid]), false, sysinfo::ProcessRefreshKind::nothing());
    let free = |limits: &sysinfo::CGroupLimits| limits.free_memory.min(limits.total_memory);
    if let Some(limits) = system.process(pid).and_then(sysinfo::Process::cgroup_limits) {
        let free = free(&limits);
        let read = cgroup::Limits { host: system.total_memory(), limit: limits.total_memory, free };
        return Some(cgroup::with_file_cache(read, |path| std::fs::read_to_string(path), cgroup::child_groups).unwrap_or(free));
    }
    system.cgroup_limits().as_ref().map(free)
}

#[cfg(not(any(target_os = "linux", target_arch = "wasm32")))]
fn container(system: &mut sysinfo::System) -> Option<u64> {
    system.cgroup_limits().map(|limits| limits.free_memory.min(limits.total_memory))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headroom_is_the_smaller_share_and_unknown_without_a_total() {
        let host = HostMemory { total: 100, available: 80, container: None };
        assert_eq!(host.headroom(), Some(80));
        assert_eq!(HostMemory { container: Some(30), ..host }.headroom(), Some(30));
        assert_eq!(HostMemory { container: Some(90), ..host }.headroom(), Some(80));
        assert_eq!(HostMemory { container: Some(0), ..host }.headroom(), Some(0));
        assert_eq!(HostMemory { total: 0, ..host }.headroom(), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn this_computer_tells_its_memory() {
        let host = read().expect("this computer tells its memory");
        assert!(host.total > 0 && host.available <= host.total, "{host:?}");
    }
}
