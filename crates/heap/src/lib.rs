//! Gives the heap memory that a long piece of work freed back to the system (#28872).
//!
//! glibc's malloc keeps the memory a program frees, for the program's later allocations, instead
//! of handing its pages back to the system. Each thread that allocates gets an arena of its own,
//! and a rebuild runs its kernel work on many worker threads. So after a rebuild, an import or a
//! clearance check, most of the memory it used and freed stays in those arenas: the process's
//! resident memory stays near the peak of the largest work so far, several times what the design
//! still holds. [`release_free_heap`] asks glibc to give those free pages back
//! (`malloc_trim(0)`), and [`ReleaseAfterLongWork`] does so after work that took long.
//!
//! Only on Linux with glibc. On every other target both do nothing: their allocators have no such
//! call.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Work shorter than this is never followed by a release ([`ReleaseAfterLongWork`]): a click, a
/// drag frame or a quick edit never waits for one.
pub const LONG_WORK: std::time::Duration = std::time::Duration::from_secs(1);

/// Work must also have taken this many times as long as the last release did. A release takes
/// longer the more free memory the arenas hold (0.04 to 0.4 s on a large design, at 0.7 to 2.5 GB
/// resident), so while one release takes about as long as the last, it adds about a twentieth at
/// most to the work it follows.
pub const WORK_PER_RELEASE: u32 = 20;

/// Give the pages of the heap memory that is free, in every thread's arena, back to the system,
/// so the process's resident memory comes down to what it still holds. Nothing the program holds
/// is moved or changed; a later allocation takes fresh pages from the system again. Safe from any
/// thread at any time: glibc locks each arena while it releases it, so an allocation on another
/// thread waits that long.
///
/// Returns whether any memory was given back. Always false where there is nothing to call (any
/// target but Linux with glibc).
pub fn release_free_heap() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        glibc::trim()
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        false
    }
}

/// Releases the free heap ([`release_free_heap`]) when dropped, if the work since
/// [`ReleaseAfterLongWork::begin`] took at least [`LONG_WORK`], and [`WORK_PER_RELEASE`] times as
/// long as the last release. Hold one for the length of a command: the memory the command freed
/// goes back to the system after it, on the thread that ran it. Not while the thread unwinds from
/// a panic.
#[must_use = "the heap is released when this is dropped"]
pub struct ReleaseAfterLongWork {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    began: std::time::Instant,
}

impl ReleaseAfterLongWork {
    /// Start timing the work.
    pub fn begin() -> Self {
        ReleaseAfterLongWork {
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            began: std::time::Instant::now(),
        }
    }
}

/// How long the last release took, in microseconds (0 before the first).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
static LAST_RELEASE_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
impl Drop for ReleaseAfterLongWork {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        let last = std::time::Duration::from_micros(LAST_RELEASE_US.load(Relaxed));
        if std::thread::panicking() || self.began.elapsed() < LONG_WORK.max(last.saturating_mul(WORK_PER_RELEASE)) {
            return;
        }
        let began = std::time::Instant::now();
        release_free_heap();
        LAST_RELEASE_US.store(u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX), Relaxed);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod glibc {
    /// `malloc_trim(0)`: glibc releases the free memory at the top of each arena's heap and the
    /// whole pages of every free chunk inside it, keeping no padding.
    #[allow(unsafe_code)]
    pub(super) fn trim() -> bool {
        // SAFETY: malloc_trim takes no pointer and reads no memory of ours. It only takes each
        // arena's lock and returns pages of chunks that are already free, so it is sound to
        // call at any time from any thread.
        unsafe { libc::malloc_trim(0) != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releasing_returns_on_every_target() {
        // On Linux with glibc this releases whatever the test harness freed; elsewhere nothing.
        let released = release_free_heap();
        if !cfg!(all(target_os = "linux", target_env = "gnu")) {
            assert!(!released);
        }
        drop(ReleaseAfterLongWork::begin());
    }

    /// Resident memory of this process, in bytes.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn resident() -> u64 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
        let kib: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        kib * 1024
    }

    /// Memory a worker thread frees below a block it still holds stays resident until it is
    /// released; releasing gives it back.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn released_memory_leaves_the_resident_set() {
        const MIB: u64 = 1024 * 1024;
        // As a kernel worker's: the blocks go into this thread's own arena. Each block is under
        // glibc's mmap threshold (128 KiB to start with), so it comes from the arena's heap.
        let (grew, released) = std::thread::spawn(|| {
            let before = resident();
            let blocks: Vec<Vec<u8>> = (0..4096).map(|_| vec![1u8; 64 * 1024]).collect();
            // Allocated after the blocks, so they are not at the top of the heap, where free
            // alone could give them back.
            let held = vec![1u8; 4096];
            drop(blocks);
            let freed = resident();
            release_free_heap();
            let after = resident();
            assert_eq!(held.len(), 4096);
            (freed.saturating_sub(before), freed.saturating_sub(after))
        })
        .join()
        .unwrap();
        // 256 MiB was written. If glibc already gave it back on its own (a tunable, or the other
        // test releasing at the same moment), there is nothing left to show.
        if grew >= 192 * MIB {
            assert!(released >= 128 * MIB, "grew by {} MiB, released only {} MiB", grew / MIB, released / MIB);
        }
    }
}
