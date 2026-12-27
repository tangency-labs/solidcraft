//! The free space of the disk a folder is on, asked before unpacking files of a size known in
//! advance.

use std::cell::Cell;
use std::path::Path;

thread_local! {
    /// Test-only answer for [`free_disk_bytes`] on the current thread.
    static OVERRIDE: Cell<Option<Option<u64>>> = const { Cell::new(None) };
}

/// The bytes a new file at `path` may take on its disk. `path` may not exist yet: its nearest
/// folder that does decides. `None` where the system does not say; a disk that fills is then found
/// by the write itself.
pub fn free_disk_bytes(path: &Path) -> Option<u64> {
    if let Some(forced) = OVERRIDE.with(Cell::get) {
        return forced;
    }
    let path = std::path::absolute(path).ok()?;
    let folder = path.ancestors().find(|folder| folder.is_dir())?;
    free_at(folder)
}

/// Asks about this folder alone: listing every disk would wait on a network drive that is gone.
#[cfg(unix)]
fn free_at(folder: &Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(folder).ok()?;
    stat.f_bavail.checked_mul(stat.f_frsize)
}

/// The local volume with the longest mount point above `folder`; a network share is `None`.
#[cfg(windows)]
fn free_at(folder: &Path) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list_specifics(sysinfo::DiskRefreshKind::nothing().with_storage()).ok()?;
    disks
        .iter()
        // A size the system did not give reads as 0.
        .filter(|disk| disk.total_space() > 0 && folder.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

#[cfg(not(any(unix, windows)))]
fn free_at(_folder: &Path) -> Option<u64> {
    None
}

/// Runs `f` on the current thread with [`free_disk_bytes`] returning `bytes`.
#[doc(hidden)]
pub fn with_free_disk_for_test<R>(bytes: Option<u64>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Option<u64>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(OVERRIDE.with(|slot| slot.replace(Some(bytes))));
    f()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_does_not_exist_yet_is_asked_about_through_its_parent() {
        let missing = std::env::temp_dir().join("solidcraft-no-such-folder/inner");
        assert!(free_disk_bytes(&missing).is_some_and(|free| free > 0));
        assert_eq!(with_free_disk_for_test(Some(5), || free_disk_bytes(&missing)), Some(5));
    }
}
