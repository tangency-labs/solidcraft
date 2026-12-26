//! Security-scoped bookmarks for the Mac App Store build (issue #26091).
//!
//! In the App Sandbox the app may touch a file outside its container only while it has access to
//! it. It gets access to a file the user picked in an Open or Save panel or opened from Finder,
//! and only for that run. A bookmark made while it has access brings the access back after a
//! relaunch:
//!
//! - [`remember`] makes one for a path the app can reach now (a design opened or saved, a file or
//!   folder picked in a panel);
//! - [`restore`] starts access to a path through its own bookmark, or through one of a folder that
//!   holds it;
//! - [`forget`] drops one.
//!
//! The bookmarks are kept as raw bytes, one file per path in the folder given to [`init`], named
//! after the SHA-256 of the path. Nothing else is kept: a bookmark says itself which file it is.
//!
//! Only the `mas` feature on macOS makes real bookmarks. Everywhere else every call does nothing
//! and [`restore`] answers that access is there, as it always is without a sandbox.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[cfg(all(feature = "mas", target_os = "macos"))]
mod macos;

#[cfg(test)]
mod tests;

/// This build makes real bookmarks: the Mac App Store build on macOS.
pub const ENABLED: bool = cfg!(all(feature = "mas", target_os = "macos"));

/// What makes and resolves bookmarks: the system's on macOS, a fake in tests.
pub trait Backend: Send + Sync {
    /// A bookmark of `path`, made while the app has access to it; None when it can't be made.
    fn create(&self, path: &Path) -> Option<Vec<u8>>;
    /// Resolves `bookmark` and starts access to the file or folder it names.
    fn start(&self, bookmark: &[u8]) -> Option<Started>;
}

/// Access started through a bookmark.
pub struct Started {
    /// Where the bookmarked file or folder is now (it may have moved since).
    pub path: PathBuf,
    /// The system asks for a fresh bookmark (the file moved, or its volume changed).
    pub stale: bool,
    /// Holds the access: dropping it stops it.
    pub access: Box<dyn Send>,
}

/// A bookmark folder, and the access started from it during this run.
pub struct Store<B> {
    dir: PathBuf,
    backend: B,
    open: Mutex<Vec<(PathBuf, Box<dyn Send>)>>,
}

impl<B: Backend> Store<B> {
    pub fn new(dir: PathBuf, backend: B) -> Self {
        Self { dir, backend, open: Mutex::new(Vec::new()) }
    }

    /// The file that keeps `path`'s bookmark.
    pub fn file(&self, path: &Path) -> PathBuf {
        use sha2::Digest as _;
        let hash = sha2::Sha256::digest(path.as_os_str().as_encoded_bytes());
        let name: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(format!("{name}.bookmark"))
    }

    /// Keep a bookmark of `path`, which the app can reach now. False when none could be made or
    /// written.
    pub fn remember(&self, path: &Path) -> bool {
        let Some(bookmark) = self.backend.create(path) else { return false };
        let file = self.file(path);
        // Written beside and renamed over, so a bookmark is never half written.
        let temp = file.with_extension("bookmark.new");
        std::fs::create_dir_all(&self.dir).is_ok() && std::fs::write(&temp, bookmark).is_ok() && std::fs::rename(&temp, &file).is_ok()
    }

    /// Start access to `path` through its own bookmark or one of a folder holding it. True when
    /// access is there now (already started in this run included).
    pub fn restore(&self, path: &Path) -> bool {
        let Ok(mut open) = self.open.lock() else { return false };
        for place in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
            if open.iter().any(|(p, _)| p == place) {
                return true;
            }
            let Ok(bookmark) = std::fs::read(self.file(place)) else { continue };
            // A bookmark that doesn't resolve now (its drive unplugged, say) is kept for later.
            let Some(started) = self.backend.start(&bookmark) else { continue };
            let here = started.path == place;
            if started.stale && here {
                // Made again while the access is on, so the next launch resolves it plainly.
                if let Some(fresh) = self.backend.create(place) {
                    let _ = std::fs::write(self.file(place), fresh);
                }
            }
            open.push((started.path, started.access));
            if here {
                return true;
            }
        }
        false
    }

    /// Drop `path`'s bookmark, and the access started through it.
    pub fn forget(&self, path: &Path) {
        if let Ok(mut open) = self.open.lock() {
            open.retain(|(p, _)| p != path);
        }
        let _ = std::fs::remove_file(self.file(path));
    }
}

static STORE: OnceLock<Store<Box<dyn Backend>>> = OnceLock::new();

impl Backend for Box<dyn Backend> {
    fn create(&self, path: &Path) -> Option<Vec<u8>> {
        (**self).create(path)
    }
    fn start(&self, bookmark: &[u8]) -> Option<Started> {
        (**self).start(bookmark)
    }
}

/// Keep bookmarks in `dir` (the settings folder's `bookmarks`). Does nothing outside the Mac App
/// Store build, or when called again.
pub fn init(dir: Option<PathBuf>) {
    #[cfg(all(feature = "mas", target_os = "macos"))]
    if let Some(dir) = dir {
        let _ = STORE.set(Store::new(dir, Box::new(macos::System)));
    }
    #[cfg(not(all(feature = "mas", target_os = "macos")))]
    let _ = dir;
}

/// Keep a bookmark of `path`, which the app can reach now ([`Store::remember`]).
pub fn remember(path: &Path) {
    if let Some(store) = STORE.get() {
        store.remember(path);
    }
}

/// Start access to `path` ([`Store::restore`]). Always true outside the Mac App Store build.
pub fn restore(path: &Path) -> bool {
    STORE.get().is_none_or(|store| store.restore(path))
}

/// Drop `path`'s bookmark ([`Store::forget`]).
pub fn forget(path: &Path) {
    if let Some(store) = STORE.get() {
        store.forget(path);
    }
}
