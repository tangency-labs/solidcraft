//! Persistent on-disk `READS` cache for `component.update_links`.
//!
//! Stores evaluated link-read metadata (`LinkRead`: warnings, repair notes, inherited body
//! properties, design metadata, body names, content digests, and which images the design has, with
//! digests of their pictures) outside design files under
//! [`crate::recovery::cache_dir()`], keyed by canonical read parameters, byte/face/mesh digests,
//! app version, source commit (`solidcraft_io::source_commit_set()`), and
//! [`solidcraft_io::import_store_identity()`] (evaluation source + kernel + platform).
//!
//! Disabled when `SOLIDCRAFT_NO_MODEL_CACHE` is set, when `import_store_identity()` is `None`,
//! on `wasm32`, and in unit tests unless a test configures a temporary folder through
//! `DiskCacheTestGuard`. Never stores geometry, never changes the `.solidcraft` design format,
//! and treats missing, truncated, corrupted, oversized, symlinked, or unwritable cache entries as
//! clean cache misses.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solidcraft_doc::Metadata;

use super::{LinkRead, LinkReadKey, READS_SIZE, SourceImages, SourceProperties, StepImportMode};
#[cfg(not(target_arch = "wasm32"))]
use crate::slicer_files::make_private;

/// The web build keeps no files: nothing is written there.
#[cfg(target_arch = "wasm32")]
fn make_private(_dir: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(not(test))]
const CACHE_SUBDIR: &str = "link-reads";
const DISK_FORMAT_VERSION: u32 = 4;
const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const PRUNE_CHECK_EVERY: usize = 32;

static PRUNE_LOCK: Mutex<()> = Mutex::new(());
static WRITE_COUNT: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
static TEST_CACHE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
#[cfg(test)]
static TEST_APP_VERSION_OVERRIDE: Mutex<Option<String>> = Mutex::new(None);
#[cfg(test)]
static TEST_COMMIT_OVERRIDE: Mutex<Option<String>> = Mutex::new(None);
#[cfg(test)]
static TEST_STORE_IDENTITY_OVERRIDE: Mutex<Option<Option<String>>> = Mutex::new(None);
#[cfg(test)]
static TEST_NO_MODEL_CACHE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct DiskConfiguration {
    row: Option<u64>,
    identity: Option<u64>,
    parameters: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    whole_bodies: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct DiskReadKey {
    file: String,
    configuration: Option<DiskConfiguration>,
    step_names: Option<String>,
    step_mode: StepImportMode,
}

impl DiskReadKey {
    fn from_key(key: &LinkReadKey) -> Self {
        let configuration = key.configuration.map(|cfg| DiskConfiguration {
            row: cfg.row,
            identity: cfg.identity,
            parameters: cfg.parameters.map_or_else(Vec::new, |p| p.pairs().to_vec()),
            whole_bodies: cfg.whole_bodies,
        });
        Self { file: key.file.to_string_lossy().into_owned(), configuration, step_names: key.step_names.clone(), step_mode: key.step_mode }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BuildIdentity {
    app_version: String,
    commit: String,
    store_identity: String,
}

fn no_model_cache() -> bool {
    let off = solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_some();
    #[cfg(test)]
    let off = off || TEST_NO_MODEL_CACHE.load(Ordering::Relaxed);
    off
}

impl BuildIdentity {
    fn current() -> Option<Self> {
        if no_model_cache() {
            return None;
        }
        #[cfg(test)]
        let store_identity = match TEST_STORE_IDENTITY_OVERRIDE.lock().ok().and_then(|g| g.clone()) {
            Some(overridden) => overridden?,
            None => solidcraft_io::import_store_identity()?,
        };
        #[cfg(not(test))]
        let store_identity = solidcraft_io::import_store_identity()?;

        #[cfg(test)]
        let app_version = TEST_APP_VERSION_OVERRIDE.lock().ok().and_then(|g| g.clone()).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
        #[cfg(not(test))]
        let app_version = env!("CARGO_PKG_VERSION").to_string();

        #[cfg(test)]
        let commit = TEST_COMMIT_OVERRIDE
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| solidcraft_io::source_commit_set().unwrap_or("unset").to_string());
        #[cfg(not(test))]
        let commit = solidcraft_io::source_commit_set().unwrap_or("unset").to_string();

        Some(Self { app_version, commit, store_identity })
    }
}

#[derive(Serialize, Deserialize)]
struct DiskReadPayload {
    format_version: u32,
    identity: BuildIdentity,
    key: DiskReadKey,
    bytes: u64,
    step: u64,
    faces: u64,
    meshes: u64,
    warnings: Vec<String>,
    repair_notes: Vec<String>,
    properties: Vec<SourceProperties>,
    metadata: Metadata,
    body_names: Vec<String>,
    images: Option<SourceImages>,
}

#[derive(Serialize)]
struct KeyDigestInput<'a> {
    format_version: u32,
    key: &'a DiskReadKey,
    bytes: u64,
    step: u64,
    faces: u64,
    meshes: u64,
}

fn cache_dir() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") || no_model_cache() {
        return None;
    }
    #[cfg(test)]
    {
        TEST_CACHE_DIR.lock().ok().and_then(|g| g.clone())
    }
    #[cfg(not(test))]
    {
        crate::recovery::cache_dir().map(|dir| dir.join(CACHE_SUBDIR))
    }
}

fn entry_file_name(key: &DiskReadKey, bytes: u64, step: u64, faces: u64, meshes: u64) -> Option<String> {
    let input = KeyDigestInput { format_version: DISK_FORMAT_VERSION, key, bytes, step, faces, meshes };
    let serialized = serde_json::to_vec(&input).ok()?;
    let digest = Sha256::digest(&serialized);
    let mut name = String::with_capacity(digest.len() * 2 + 5);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(".json");
    Some(name)
}

fn dir_is_safe(dir: &Path) -> bool {
    match fs::symlink_metadata(dir) {
        Ok(meta) => !meta.file_type().is_symlink() && meta.is_dir(),
        Err(_) => true,
    }
}

/// Load a persisted [`LinkRead`] entry matching `(key, bytes, step, faces, meshes)` and the
/// current build identity. Any missing, symlinked, oversized, disabled, or corrupted entry
/// returns `None`.
pub(super) fn load(key: &LinkReadKey, bytes: u64, step: u64, faces: u64, meshes: u64) -> Option<LinkRead> {
    let identity = BuildIdentity::current()?;
    let dir = cache_dir()?;
    if !dir_is_safe(&dir) {
        return None;
    }
    let disk_key = DiskReadKey::from_key(key);
    let name = entry_file_name(&disk_key, bytes, step, faces, meshes)?;
    let path = dir.join(name);
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_ENTRY_BYTES as u64 {
        return None;
    }
    let raw = fs::read(&path).ok()?;
    if raw.len() > MAX_ENTRY_BYTES {
        return None;
    }
    let payload: DiskReadPayload = serde_json::from_slice(&raw).ok()?;
    if payload.format_version != DISK_FORMAT_VERSION
        || payload.identity != identity
        || payload.key != disk_key
        || payload.bytes != bytes
        || payload.step != step
        || payload.faces != faces
        || payload.meshes != meshes
    {
        return None;
    }
    Some(LinkRead {
        bytes: payload.bytes,
        step: payload.step,
        faces: payload.faces,
        warnings: payload.warnings,
        repair_notes: payload.repair_notes,
        properties: payload.properties,
        metadata: payload.metadata,
        meshes: payload.meshes,
        body_names: payload.body_names,
        images: payload.images.map(std::sync::Arc::new),
    })
}

/// Persist `read` under `key` atomically, pruning oldest entries if the cache exceeds bounds.
/// Disabled or failed writes (such as read-only folders, `NO_MODEL_CACHE`, or untrusted build
/// identity) are silently ignored.
pub(super) fn store(key: &LinkReadKey, read: &LinkRead) {
    let Some(identity) = BuildIdentity::current() else {
        return;
    };
    let Some(dir) = cache_dir() else {
        return;
    };
    if !dir_is_safe(&dir) || make_private(&dir).is_err() || !dir_is_safe(&dir) {
        return;
    }
    let disk_key = DiskReadKey::from_key(key);
    let Some(name) = entry_file_name(&disk_key, read.bytes, read.step, read.faces, read.meshes) else {
        return;
    };
    let path = dir.join(name);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink() || !m.is_file()) {
        return;
    }
    let payload = DiskReadPayload {
        format_version: DISK_FORMAT_VERSION,
        identity,
        key: disk_key,
        bytes: read.bytes,
        step: read.step,
        faces: read.faces,
        meshes: read.meshes,
        warnings: read.warnings.clone(),
        repair_notes: read.repair_notes.clone(),
        properties: read.properties.clone(),
        metadata: read.metadata.clone(),
        body_names: read.body_names.clone(),
        images: read.images.as_deref().cloned(),
    };
    let Ok(packed) = serde_json::to_vec(&payload) else {
        return;
    };
    if packed.len() > MAX_ENTRY_BYTES {
        return;
    }
    if solidcraft_io::safe_write::write_atomic_no_follow_private(&path, &packed).is_err() {
        return;
    }
    if WRITE_COUNT.fetch_add(1, Ordering::Relaxed).is_multiple_of(PRUNE_CHECK_EVERY) {
        prune_dir(&dir, READS_SIZE, MAX_TOTAL_BYTES);
    }
}

pub(super) fn prune_dir(dir: &Path, max_entries: usize, max_total_bytes: u64) {
    let Ok(_guard) = PRUNE_LOCK.try_lock() else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let size = meta.len();
        total_bytes = total_bytes.saturating_add(size);
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((modified, size, path));
    }
    if files.len() <= max_entries && total_bytes <= max_total_bytes {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    let mut remaining = files.len();
    for (_, size, path) in files {
        if remaining <= max_entries && total_bytes <= max_total_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(size);
        }
    }
}

#[cfg(test)]
pub(super) struct DiskCacheTestGuard {
    previous: Option<PathBuf>,
}

#[cfg(test)]
impl DiskCacheTestGuard {
    pub(super) fn new(dir: PathBuf) -> Self {
        let previous = TEST_CACHE_DIR.lock().ok().and_then(|mut guard| guard.replace(dir));
        Self { previous }
    }
}

#[cfg(test)]
impl Drop for DiskCacheTestGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = TEST_CACHE_DIR.lock() {
            *guard = self.previous.take();
        }
    }
}

#[cfg(test)]
enum OverrideRestore {
    AppVersion(Option<String>),
    Commit(Option<String>),
    StoreIdentity(Option<Option<String>>),
    NoModelCache(bool),
}

#[cfg(test)]
pub(super) struct TestVersionOverrideGuard(OverrideRestore);

#[cfg(test)]
impl TestVersionOverrideGuard {
    pub(super) fn app_version(version: &str) -> Self {
        let previous = TEST_APP_VERSION_OVERRIDE.lock().ok().and_then(|mut guard| guard.replace(version.to_string()));
        Self(OverrideRestore::AppVersion(previous))
    }

    pub(super) fn commit(commit: &str) -> Self {
        let previous = TEST_COMMIT_OVERRIDE.lock().ok().and_then(|mut guard| guard.replace(commit.to_string()));
        Self(OverrideRestore::Commit(previous))
    }

    pub(super) fn store_identity(identity: Option<&str>) -> Self {
        let previous = TEST_STORE_IDENTITY_OVERRIDE.lock().ok().and_then(|mut guard| guard.replace(identity.map(str::to_string)));
        Self(OverrideRestore::StoreIdentity(previous))
    }

    pub(super) fn no_model_cache() -> Self {
        let previous = TEST_NO_MODEL_CACHE.swap(true, Ordering::Relaxed);
        Self(OverrideRestore::NoModelCache(previous))
    }
}

#[cfg(test)]
impl Drop for TestVersionOverrideGuard {
    fn drop(&mut self) {
        match &mut self.0 {
            OverrideRestore::AppVersion(previous) => {
                if let Ok(mut guard) = TEST_APP_VERSION_OVERRIDE.lock() {
                    *guard = previous.take();
                }
            }
            OverrideRestore::Commit(previous) => {
                if let Ok(mut guard) = TEST_COMMIT_OVERRIDE.lock() {
                    *guard = previous.take();
                }
            }
            OverrideRestore::StoreIdentity(previous) => {
                if let Ok(mut guard) = TEST_STORE_IDENTITY_OVERRIDE.lock() {
                    *guard = previous.take();
                }
            }
            OverrideRestore::NoModelCache(previous) => {
                TEST_NO_MODEL_CACHE.store(*previous, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
pub(super) fn test_cache_file_paths(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json")).collect()
}
