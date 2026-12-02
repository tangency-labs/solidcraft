//! How many compiles and links the builds xtask starts run at once: one per [`GB_PER_JOB`] of
//! the memory this machine has free, never more than one per CPU, as CI sizes its own builds
//! (scripts/ci/build-jobs.sh). Cargo's default is one per CPU whatever the memory, and the
//! workspace's test build needs more than a laptop has for that: the engine's and the UI's test
//! crates take up to 15 GB each to compile, and each test binary 3 to 4 GB to link. With 16 CPUs
//! and 31 GB, 13 links and those two compiles at once filled 32 GB of swap and the build stopped
//! making progress. A `CARGO_BUILD_JOBS` the caller sets wins; where the memory can't be read,
//! Cargo keeps its default.

use std::sync::OnceLock;

/// Memory each parallel job may use, in GB. CI uses 3; xtask builds the whole workspace's tests at
/// once, where the big crates' compiles overlap the links, so it leaves each job a little more.
pub const GB_PER_JOB: u64 = 4;

/// `CARGO_BUILD_JOBS` for the builds xtask starts, or `None` to leave Cargo's own choice: the
/// caller set it, or this machine's memory can't be read. Worked out (and reported) once.
pub fn jobs() -> Option<usize> {
    static JOBS: OnceLock<Option<usize>> = OnceLock::new();
    *JOBS.get_or_init(|| {
        if std::env::var_os("CARGO_BUILD_JOBS").is_some() {
            return None;
        }
        let kib = available_kib()?;
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        let jobs = for_memory(kib, cpus);
        eprintln!(
            "xtask: {} GB of memory free, {cpus} CPUs: CARGO_BUILD_JOBS={jobs} (one job per {GB_PER_JOB} GB; set CARGO_BUILD_JOBS to choose)",
            kib / 1_048_576
        );
        Some(jobs)
    })
}

/// One job per [`GB_PER_JOB`] of `kib`, at least one and at most `cpus`.
fn for_memory(kib: u64, cpus: usize) -> usize {
    let jobs = usize::try_from(kib / 1_048_576 / GB_PER_JOB).unwrap_or(usize::MAX);
    jobs.clamp(1, cpus.max(1))
}

/// The memory free for new work, in KiB: Linux's `MemAvailable`, or a cgroup's limit when that
/// is lower; on macOS, the machine's memory (it reports no simple "available").
fn available_kib() -> Option<u64> {
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        let available = meminfo_available(&meminfo)?;
        let limit = ["/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"]
            .iter()
            .find_map(|f| std::fs::read_to_string(f).ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|bytes| bytes / 1024);
        return Some(limit.map_or(available, |l| l.min(available)));
    }
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
        return String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok().map(|bytes| bytes / 1024);
    }
    None
}

/// `MemAvailable` from /proc/meminfo, in KiB.
fn meminfo_available(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|l| l.strip_prefix("MemAvailable:")).and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_per_four_gb_within_the_cpus() {
        let gb = 1_048_576;
        assert_eq!(for_memory(31 * gb, 16), 7);
        assert_eq!(for_memory(200 * gb, 16), 16);
        assert_eq!(for_memory(gb, 16), 1);
        assert_eq!(for_memory(0, 16), 1);
        assert_eq!(for_memory(64 * gb, 0), 1);
    }

    #[test]
    fn reads_memavailable() {
        let meminfo = "MemTotal:       32617860 kB\nMemFree:         1234567 kB\nMemAvailable:   25165824 kB\n";
        assert_eq!(meminfo_available(meminfo), Some(25_165_824));
        assert_eq!(meminfo_available("MemTotal: 1 kB\n"), None);
    }
}
