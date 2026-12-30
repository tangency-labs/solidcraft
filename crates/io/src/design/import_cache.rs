//! Local copies of untouched imports, using the saved-design model cache and its trust rules.
//! This is disposable application data, not a design-format extension.
use super::*;
use std::io::Write;
use std::path::{Path, PathBuf};

const BINDING: &str = "cache/import.json";
const MAX_BINDING: usize = 1 << 20;
const MAX_ENTRIES: usize = 500;
const IMPORT_CACHE_BYTES: u64 = 512 << 20;
static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// A converted STEP import's entry ([`ImportCache::step_store`]).
const STORED_EXT: &str = "step-import";
/// Framing magic prefixed to `.step-import` entries so stale entries from earlier evaluation
/// sources can be identified from their header without decompressing their payloads (#35637).
const STORED_MAGIC: &[u8; 8] = b"SCIMP01\0";
const MAX_STORED_IDENTITY: usize = 4096;
/// Grace period before another build's entries are pruned: keeps caches warm when two versions
/// (e.g. a release and a newer build, or a separate CLI) share one folder, while still dropping
/// entries abandoned after an update (#35637).
const OTHER_BUILD_TTL: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);
/// Writes still waiting for what they store to be complete ([`ImportCache::write_after`]), by
/// entry path. Each stays listed until it is done, so every reader and [`ImportCache::clear`]
/// that comes while it runs waits for it.
type Pending = Vec<(PathBuf, std::sync::Arc<Done>)>;
static PENDING: std::sync::Mutex<Pending> = std::sync::Mutex::new(Vec::new());

/// Whether a pending write has finished (the write returned, or its thread ended), and how many
/// wait for it.
#[derive(Default)]
struct Done {
    state: std::sync::Mutex<(bool, usize)>,
    changed: std::sync::Condvar,
}

impl Done {
    fn lock(&self) -> std::sync::MutexGuard<'_, (bool, usize)> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn is_done(&self) -> bool {
        self.lock().0
    }

    fn wait(&self) {
        let mut state = self.lock();
        state.1 += 1;
        while !state.0 {
            state = self.changed.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        state.1 -= 1;
    }
}

/// Marks its write done when dropped: after the write returned, or if it panicked.
struct Finished(std::sync::Arc<Done>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.lock().0 = true;
        self.0.changed.notify_all();
    }
}

/// Cached exact mass properties and tight bounds stored in [`BINDING`] alongside an import cache
/// entry's bodies, as raw IEEE-754 bit patterns.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
struct CachedMeasure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mass_bits: Option<[u64; 5]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds_bits: Option<[u64; 6]>,
}

/// Precompute exact mass properties and tight bounding boxes for non-mesh bodies not yet measured,
/// deduplicated by underlying record identity, in parallel. Individual measurement failures are
/// ignored so an unmeasurable body never prevents caching.
fn warm_model_measures(bodies: &[solidcraft_kernel::Body]) {
    let mut seen = HashSet::with_capacity(bodies.len());
    let to_measure: Vec<&solidcraft_kernel::Body> =
        bodies.iter().filter(|b| !b.is_mesh() && (!b.has_cached_mass() || !b.has_cached_exact_bounds()) && seen.insert(b.solid_id())).collect();
    if to_measure.is_empty() {
        return;
    }
    let results = solidcraft_kernel::measure_mass_many(&to_measure);
    for (body, res) in to_measure.into_iter().zip(results) {
        if res.is_err() && !body.has_cached_exact_bounds() {
            let _ = body.exact_bounds();
        }
    }
}

/// One bounded store across application updates. Entries of other builds whose build identity
/// does not match the running build are dropped once they have gone unused for
/// [`OTHER_BUILD_TTL`] (on write and via [`Self::prune_stale`] at startup), unless
/// [`Self::keep_other_builds`] is set (for cross-build stores such as `opened-designs`, which
/// [`Self::read_design`] still adopts across updates).
#[derive(Clone)]
pub struct ImportCache {
    directory: PathBuf,
    pub(super) budget: u64,
    keep_other_builds: bool,
}

impl ImportCache {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory, budget: IMPORT_CACHE_BYTES, keep_other_builds: false }
    }

    /// Size of this store only. Larger stores can hold proportionally more designs too.
    #[must_use]
    pub fn with_budget_mib(mut self, mib: u32) -> Self {
        self.budget = u64::from(mib.clamp(1, 65_536)) << 20;
        self
    }

    fn entry_limit(&self) -> usize {
        (MAX_ENTRIES as u64 * self.budget / IMPORT_CACHE_BYTES).max(MAX_ENTRIES as u64) as usize
    }

    /// Keep entries written by other builds (only evicting them under the size/count budget):
    /// for cross-build stores such as `opened-designs`, whose keys exclude the build identity
    /// ([`Self::design_key`]) and whose entries are still read across updates ([`Self::read_design`]).
    #[must_use]
    pub fn keep_other_builds(mut self) -> Self {
        self.keep_other_builds = true;
        self
    }

    /// Exact source bytes, file name (which affects component names and format detection),
    /// and import options, plus the saved-design cache's producer and kernel identity.
    /// The bytes are hashed with the header's volatile timestamp pinned (see
    /// [`solidcraft_geom::step_text`]), so re-exporting unchanged geometry with only the
    /// FILE_NAME timestamp different hits the same entry.
    pub fn key(bytes: &[u8], file: &str, options: &Value) -> String {
        digest(
            json!([
                digest(solidcraft_geom::step_text::normalize_header_timestamps(bytes).as_ref()),
                Path::new(file).file_name().map(|f| f.to_string_lossy()),
                options,
                native_cache::identity()
            ])
            .to_string()
            .as_bytes(),
        )
    }

    /// A cache of its own in the folder `name` inside this one, with the same budget: entries
    /// there never evict this cache's, nor these theirs.
    pub fn within(&self, name: &str) -> Self {
        Self { directory: self.directory.join(name), budget: self.budget, keep_other_builds: self.keep_other_builds }
    }

    /// The key of the model this build evaluated for the design read from `content`
    /// ([`crate::DesignFile::content`]: what its file holds and the format this build read it as)
    /// opened from `file`. A design may read files beside it (a font), so the caller passes
    /// an empty path only for a model shared across folders for a self-contained design.
    /// The key includes the cache's format and
    /// the kernel by name ([`native_cache::kept_identity`]): never the build's version, commit or
    /// source, so a later build takes it as it takes a design's own saved model.
    pub fn design_key(content: &str, file: &str) -> String {
        digest(json!(["opened-design", content, file, native_cache::kept_identity()]).to_string().as_bytes())
    }

    /// The model kept for a design as `key` ([`Self::design_key`], [`Self::write`]), and whether
    /// this build computed it (else another build did: [`CacheStanding::Stale`]). Any absent,
    /// incompatible or damaged entry is a miss; a write of it still pending is waited for first.
    /// Its document is read once, as an open reads a design's own model and document.
    pub fn read_design(&self, key: &str) -> Option<(solidcraft_doc::SavedModel, bool)> {
        self.read_design_with_model(key).map(|(saved, current, _)| (saved, current))
    }

    /// Like [`Self::read_design`], also giving the caller the model used to check the entry.
    /// An older design can use its states to resolve picks before matching the saved fingerprints.
    pub fn read_design_with_model(&self, key: &str) -> Option<(solidcraft_doc::SavedModel, bool, solidcraft_doc::Model)> {
        let path = self.path(key)?;
        self.join_pending(Some(&path));
        if !std::fs::symlink_metadata(&path).ok()?.file_type().is_file() {
            return None;
        }
        let file = std::fs::File::open(path).ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > self.budget.min(max_design() as u64) {
            return None;
        }
        let mut reader = DesignContainerReader::new(file).ok()?;
        let binding: Value = serde_json::from_slice(&reader.reader.limited_part(BINDING, MAX_BINDING).ok()?).ok()?;
        if binding.get("key").and_then(Value::as_str) != Some(key) {
            return None;
        }
        // `read_document` reads, migrates and validates the document next, under the design file
        // limit the entry was written under: the model leaves that to it, so the document is
        // neither parsed twice nor refused past the 16 MiB a standalone preview allows.
        let (model, standing) = reader.cache_before_document()?;
        let doc = reader.read_document().ok()?;
        // No partial acceptance: feature fingerprints and every saved state must match too.
        let checked = solidcraft_doc::Model::adopt(&doc, &model).ok()?;
        Some((model, standing == native_cache::CacheStanding::Current, checked))
    }

    fn path(&self, key: &str) -> Option<PathBuf> {
        self.entry(key, "sc")
    }

    /// The entry `key` with extension `ext`, when `key` is one this cache makes (64 hex digits).
    fn entry(&self, key: &str, ext: &str) -> Option<PathBuf> {
        (key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())).then(|| self.directory.join(format!("{key}.{ext}")))
    }

    /// The converted STEP imports of designs this build opens, kept in this cache beside the
    /// opened files and under its budget ([`solidcraft_kernel::ImportStore`]): `None` when this
    /// build trusts no cache.
    pub fn step_store(&self) -> Option<std::sync::Arc<dyn solidcraft_kernel::ImportStore>> {
        let identity = native_cache::import_store_identity()?;
        Some(std::sync::Arc::new(StepStore { cache: self.clone(), identity }))
    }

    /// The kept import `key` ([`STORED_EXT`]), decompressed when its framed identity matches
    /// `identity`; any absent, mismatched, oversized or damaged entry is a miss.
    fn read_stored(&self, key: &str, identity: &str) -> Option<Vec<u8>> {
        let path = self.entry(key, STORED_EXT)?;
        let metadata = std::fs::symlink_metadata(&path).ok()?;
        if !metadata.file_type().is_file() || metadata.len() > self.budget {
            return None;
        }
        let mut file = std::fs::File::open(&path).ok()?;
        if read_stored_identity(&mut file).ok().flatten()? != identity.as_bytes() {
            return None;
        }
        let limit = max_expanded().saturating_mul(4) as u64;
        let mut bytes = Vec::new();
        flate2::read::DeflateDecoder::new(std::io::BufReader::new(file)).take(limit.saturating_add(1)).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > limit {
            return None;
        }
        // Read: it is the newest entry to keep when the cache is pruned.
        let _ = std::fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        Some(bytes)
    }

    /// Keep `bytes` as import `key`, framed with `identity` and compressed, replacing the file
    /// atomically.
    fn write_stored(&self, key: &str, identity: &str, bytes: &[u8]) -> Result<()> {
        let path = self.entry(key, STORED_EXT).ok_or_else(|| invalid("import cache key"))?;
        let id_bytes = identity.as_bytes();
        if id_bytes.len() > MAX_STORED_IDENTITY {
            return Err(invalid("import store identity size"));
        }
        let id_len = u32::try_from(id_bytes.len()).map_err(invalid)?;
        let mut framed = Vec::new();
        framed.extend_from_slice(STORED_MAGIC);
        framed.extend_from_slice(&id_len.to_le_bytes());
        framed.extend_from_slice(id_bytes);
        let mut encoder = flate2::write::DeflateEncoder::new(framed, flate2::Compression::fast());
        encoder.write_all(bytes).map_err(invalid)?;
        let packed = encoder.finish().map_err(invalid)?;
        if packed.len() as u64 > self.budget {
            return Err(invalid("import cache size"));
        }
        std::fs::create_dir_all(&self.directory).map_err(invalid)?;
        let _writer = WRITER.lock().map_err(|_| invalid("import cache lock"))?;
        if std::fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.file_type().is_file()) {
            return Err(invalid("import cache entry is not a regular file"));
        }
        self.prune(packed.len() as u64, MAX_ENTRIES - 1)?;
        crate::write_atomic(&path, &packed, false).map_err(invalid)?;
        self.prune(0, MAX_ENTRIES)
    }

    /// Any absent, incompatible or damaged entry is a miss, before the caller changes a design.
    /// A write of the entry still pending ([`Self::write_after`]) is waited for first.
    pub fn read(&self, key: &str) -> Option<(Document, solidcraft_doc::SavedModel, Value)> {
        let path = self.path(key)?;
        self.join_pending(Some(&path));
        if !std::fs::symlink_metadata(&path).ok()?.file_type().is_file() {
            return None;
        }
        let file = std::fs::File::open(&path).ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > self.budget.min(max_design() as u64) {
            return None;
        }
        let mut reader = DesignContainerReader::new(file).ok()?;
        let binding: Value = serde_json::from_slice(&reader.reader.limited_part(BINDING, MAX_BINDING).ok()?).ok()?;
        if binding.get("key").and_then(Value::as_str) != Some(key) {
            return None;
        }
        let model = reader.geometry()?;
        if let Some(raw_measures) = binding.get("measures") {
            let measures: Vec<CachedMeasure> = serde_json::from_value(raw_measures.clone()).ok()?;
            if measures.len() != model.bodies.len() {
                return None;
            }
            for (body, m) in model.bodies.iter().zip(measures) {
                if !body.seed_cached_measure_bits(m.mass_bits, m.bounds_bits) {
                    return None;
                }
            }
        }
        let doc = reader.read_document().ok()?;
        // No partial acceptance: feature fingerprints and every saved state must match too.
        solidcraft_doc::Model::adopt(&doc, &model).ok()?;
        let reply = binding.get("reply")?.as_object()?.clone();
        // Read: it is the newest entry to keep when the cache is pruned, and stays fresh if
        // another installed version shares this cache folder.
        let _ = std::fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        Some((doc, model, Value::Object(reply)))
    }

    /// Called only immediately after import, before any stand-up answer or subsequent edit.
    /// If the normal writer cannot keep a model, leave no entry that would re-import on a hit.
    pub fn write(&self, key: &str, doc: &Document, model: &solidcraft_doc::SavedModel, reply: &Value) -> Result<()> {
        let path = self.path(key).ok_or_else(|| invalid("import cache key"))?;
        let bytes = write_design_container_with_cache(doc, DesignCompression::Fast, None, Some(model))?;
        let mut reader = DesignContainerReader::new(Cursor::new(&bytes))?;
        if reader.reader.limited_part(native_cache::ENTRIES[0], native_cache::max_manifest()).is_err() {
            return Err(invalid("import model was not stored"));
        }
        let measures: Vec<CachedMeasure> = model
            .bodies
            .iter()
            .map(|b| {
                let (mass_bits, bounds_bits) = b.cached_measure_bits();
                CachedMeasure { mass_bits, bounds_bits }
            })
            .collect();
        let has_measures = measures.iter().any(|m| m.mass_bits.is_some() || m.bounds_bits.is_some());
        let make_binding = |with_measures: bool| -> Result<Vec<u8>> {
            let mut binding_json = json!({"key": key, "reply": reply});
            if !self.keep_other_builds {
                binding_json["identity"] = native_cache::identity();
                binding_json["evaluation"] = json!(native_cache::evaluation());
            }
            if with_measures {
                binding_json["measures"] = serde_json::to_value(&measures).map_err(invalid)?;
            }
            serde_json::to_vec(&binding_json).map_err(invalid)
        };
        let mut binding = make_binding(has_measures)?;
        if binding.len() > MAX_BINDING && has_measures {
            binding = make_binding(false)?;
        }
        if binding.len() > MAX_BINDING {
            return Err(invalid("import reply size"));
        }
        let mut zip = zip::ZipWriter::new_append(Cursor::new(bytes)).map_err(invalid)?;
        zip.start_file(BINDING, zip::write::SimpleFileOptions::default()).map_err(invalid)?;
        zip.write_all(&binding).map_err(invalid)?;
        let bytes = zip.finish().map_err(invalid)?.into_inner();
        if bytes.len() as u64 > self.budget.min(max_design() as u64) {
            return Err(invalid("import cache size"));
        }
        std::fs::create_dir_all(&self.directory).map_err(invalid)?;
        // Serialize eviction and writes within this process. Atomic replacement also keeps
        // concurrent application instances from reading an incomplete entry.
        let _writer = WRITER.lock().map_err(|_| invalid("import cache lock"))?;
        // Design saves deliberately follow links; disposable cache entries must never replace
        // a linked file outside this store.
        if std::fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.file_type().is_file()) {
            return Err(invalid("import cache entry is not a regular file"));
        }
        self.prune(bytes.len() as u64, self.entry_limit() - 1)?;
        crate::write_atomic(&path, &bytes, false).map_err(invalid)?;
        self.prune(0, self.entry_limit())
    }

    /// [`Self::write`], once `finish` has completed the model (SMLib's check of an import's parts,
    /// which runs on after the import shows): on a thread of its own, so the caller does not
    /// wait. The entry names the kernel of the caller's work. Nothing is written when `finish` says the model no longer stands. A later [`Self::read`] of the entry or [`Self::clear`] waits for it.
    pub fn write_after(
        &self,
        key: String,
        doc: Document,
        mut model: solidcraft_doc::SavedModel,
        reply: Value,
        finish: impl FnOnce(&mut solidcraft_doc::SavedModel) -> bool + Send + 'static,
    ) {
        let Some(path) = self.path(&key) else { return };
        let cache = self.clone();
        let level = ASKED_SAVED_MODEL_LEVEL.with(|asked| asked.get());
        let done = std::sync::Arc::new(Done::default());
        let finished = Finished(done.clone());
        let write = move || {
            // Marks the write done when this closure ends, written or not.
            let _finished = finished;
            // `finish` may say the model no longer stands (an import's check healed a part).
            if !finish(&mut model) {
                return;
            }
            warm_model_measures(&model.bodies);
            if let Err(e) = with_saved_model_level(level, || cache.write(&key, &doc, &model, &reply)) {
                log::info!("import was not cached: {e}");
            }
        };
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (path, done);
            write();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // Listed before the thread starts, so no reader can come between them; a write
            // that cannot start drops its closure, which marks it done.
            {
                let mut pending = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                pending.retain(|(_, d)| !d.is_done());
                pending.push((path, done));
            }
            if let Err(e) = std::thread::Builder::new().name("import-cache".into()).spawn(solidcraft_kernel::held_kernel::carrying(write)) {
                log::info!("import was not cached: {e}");
            }
        }
    }

    /// Wait for the pending writes of the entry at `path`, or of every entry of this cache. They
    /// stay listed while waited for, so a reader or clear that comes meanwhile waits too.
    fn join_pending(&self, path: Option<&Path>) {
        let mine: Vec<std::sync::Arc<Done>> = {
            let mut pending = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            pending.retain(|(_, d)| !d.is_done());
            pending.iter().filter(|(p, _)| path.map_or(p.starts_with(&self.directory), |path| p == path)).map(|(_, d)| d.clone()).collect()
        };
        for done in mine {
            done.wait();
        }
    }

    /// Wait for every write of this cache still pending ([`Self::write_after`]).
    pub fn wait_for_writes(&self) {
        self.join_pending(None);
    }

    /// How many wait for the pending writes of the entry at `path`.
    #[cfg(test)]
    pub(super) fn waiting_for(path: &Path) -> usize {
        let pending = PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.iter().filter(|(p, _)| p == path).map(|(_, d)| d.lock().1).sum()
    }

    fn entries(&self) -> Result<Vec<(std::time::SystemTime, PathBuf, u64)>> {
        let mut entries = Vec::new();
        let dir = match std::fs::read_dir(&self.directory) {
            Ok(dir) => dir,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(entries),
            Err(e) => return Err(invalid(e)),
        };
        for entry in dir {
            let entry = entry.map_err(invalid)?;
            let path = entry.path();
            let managed = path.file_stem().and_then(|name| name.to_str()).and_then(|key| self.path(key)).is_some();
            if managed && entry.file_type().map_err(invalid)?.is_file() && path.extension().is_some_and(|e| e == "sc" || e == STORED_EXT) {
                let meta = entry.metadata().map_err(invalid)?;
                entries.push((meta.modified().map_err(invalid)?, path, meta.len()));
            }
        }
        entries.sort();
        Ok(entries)
    }

    /// Whether a managed `.sc` or `.step-import` entry at `path` can still match this running
    /// build. Returns `None` when [`Self::keep_other_builds`] is set, when persistent kernel
    /// caching is disabled, for unknown extensions, or on transient I/O errors (so nothing is
    /// deleted uncertainly). Returns `Some(false)` for entries of earlier builds/evaluation
    /// sources or corrupt files that can never match again.
    fn entry_matches_current_build(&self, path: &Path) -> Option<bool> {
        if self.keep_other_builds {
            return None;
        }
        let ext = path.extension().and_then(std::ffi::OsStr::to_str)?;
        if ext == STORED_EXT {
            let current_id = native_cache::import_store_identity()?;
            let meta = std::fs::symlink_metadata(path).ok()?;
            if !meta.file_type().is_file() {
                return None;
            }
            let mut file = std::fs::File::open(path).ok()?;
            let file_meta = file.metadata().ok()?;
            if !file_meta.is_file() {
                return None;
            }
            if file_meta.len() > self.budget {
                return Some(false);
            }
            return match read_stored_identity(&mut file) {
                Ok(Some(id)) => Some(id == current_id.as_bytes()),
                Ok(None) => Some(false),
                Err(_) => None,
            };
        }
        if ext != "sc" {
            return None;
        }
        solidcraft_kernel::persistent_cache_kernel()?;
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.file_type().is_file() {
            return None;
        }
        let file = std::fs::File::open(path).ok()?;
        let file_meta = file.metadata().ok()?;
        if !file_meta.is_file() {
            return None;
        }
        if file_meta.len() > self.budget.min(max_design() as u64) {
            return Some(false);
        }
        let mut archive = match zip::ZipArchive::new(file) {
            Ok(archive) => archive,
            Err(zip::result::ZipError::Io(_)) => return None,
            Err(_) => return Some(false),
        };
        let binding_bytes = {
            let entry = match archive.by_name(BINDING) {
                Ok(entry) => entry,
                Err(zip::result::ZipError::Io(_)) => return None,
                Err(_) => return Some(false),
            };
            let mut buf = Vec::new();
            match entry.take((MAX_BINDING as u64).saturating_add(1)).read_to_end(&mut buf) {
                Ok(_) if buf.len() <= MAX_BINDING => buf,
                Ok(_) => return Some(false),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof) => return Some(false),
                Err(_) => return None,
            }
        };
        let Ok(binding) = serde_json::from_slice::<Value>(&binding_bytes) else {
            return Some(false);
        };
        if let Some(id) = binding.get("identity") {
            let eval_matches = binding.get("evaluation").and_then(Value::as_str) == Some(native_cache::evaluation().as_str());
            return Some(*id == native_cache::identity() && eval_matches);
        }
        // Entries written by earlier versions without `"identity"` in `cache/import.json`: check
        // the identity fields of `cache/model.json` directly by streaming.
        let manifest_entry = match archive.by_name(native_cache::ENTRIES[0]) {
            Ok(entry) => entry,
            Err(zip::result::ZipError::Io(_)) => return None,
            Err(_) => return Some(false),
        };
        let limit = (native_cache::max_manifest() as u64).saturating_add(1);
        native_cache::manifest_matches_import_build(manifest_entry.take(limit))
    }

    fn remove_entry(path: &Path) -> Result<bool> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(invalid(e)),
        }
    }

    fn is_expired_other_build(modified: std::time::SystemTime, now: std::time::SystemTime) -> bool {
        now.duration_since(modified).is_ok_and(|age| age >= OTHER_BUILD_TTL)
    }

    fn prune(&self, incoming: u64, count: usize) -> Result<()> {
        let now = std::time::SystemTime::now();
        let entries = self.entries()?;
        let mut kept = Vec::new();
        for (modified, path, len) in entries {
            if !self.keep_other_builds && Self::is_expired_other_build(modified, now) && self.entry_matches_current_build(&path) == Some(false) {
                let _ = Self::remove_entry(&path)?;
                continue;
            }
            kept.push((modified, path, len));
        }
        let mut size = kept.iter().fold(incoming, |n, (_, _, len)| n.saturating_add(*len));
        let mut left = kept.len();
        for (_, path, len) in kept {
            if size <= self.budget && left <= count {
                break;
            }
            let _ = Self::remove_entry(&path)?;
            size = size.saturating_sub(len);
            left = left.saturating_sub(1);
        }
        Ok(())
    }

    /// Drop any managed `.sc` or `.step-import` entries in this store whose build identity does
    /// not match the running build and that have gone unused for at least [`OTHER_BUILD_TTL`],
    /// returning how many entries were removed. No-op when [`Self::keep_other_builds`] is set or
    /// persistent kernel caching is disabled.
    pub fn prune_stale(&self) -> Result<usize> {
        if self.keep_other_builds || solidcraft_kernel::persistent_cache_kernel().is_none() {
            return Ok(0);
        }
        let _writer = WRITER.lock().map_err(|_| invalid("import cache lock"))?;
        let now = std::time::SystemTime::now();
        let entries = self.entries()?;
        let mut removed = 0usize;
        for (modified, path, _) in entries {
            if Self::is_expired_other_build(modified, now) && self.entry_matches_current_build(&path) == Some(false) && Self::remove_entry(&path)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn clear(&self) -> Result<usize> {
        self.join_pending(None);
        let _writer = WRITER.lock().map_err(|_| invalid("import cache lock"))?;
        let entries = self.entries()?;
        for (_, path, _) in &entries {
            std::fs::remove_file(path).map_err(invalid)?;
        }
        Ok(entries.len())
    }
}

/// Read the identity header prefixed to a framed `.step-import` file (`STORED_MAGIC` + u32 LE
/// length + UTF-8 identity bytes), advancing `file` to the start of the Deflate payload.
/// Returns `Ok(None)` for unframed/legacy/truncated headers and `Err(_)` for transient I/O errors.
fn read_stored_identity(file: &mut std::fs::File) -> std::io::Result<Option<Vec<u8>>> {
    let mut prefix = [0u8; 12];
    match file.read_exact(&mut prefix) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if prefix.get(..8) != Some(STORED_MAGIC.as_slice()) {
        return Ok(None);
    }
    let Some(len_bytes) = prefix.get(8..12).and_then(|s| <[u8; 4]>::try_from(s).ok()) else {
        return Ok(None);
    };
    let Ok(id_len) = usize::try_from(u32::from_le_bytes(len_bytes)) else {
        return Ok(None);
    };
    if id_len > MAX_STORED_IDENTITY {
        return Ok(None);
    }
    let mut id = vec![0u8; id_len];
    match file.read_exact(&mut id) {
        Ok(()) => Ok(Some(id)),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    }
}

/// [`ImportCache::step_store`]: the kernel's converted imports, in the cache's folder.
struct StepStore {
    cache: ImportCache,
    identity: String,
}

impl solidcraft_kernel::ImportStore for StepStore {
    fn identity(&self) -> &str {
        &self.identity
    }

    fn read(&self, key: &str) -> Option<Vec<u8>> {
        self.cache.read_stored(key, &self.identity)
    }

    fn write(&self, key: &str, bytes: &[u8]) {
        if let Err(e) = self.cache.write_stored(key, &self.identity, bytes) {
            log::info!("a STEP import was not kept: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFIX: &[u8] = b"ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('demo'),'2;1');\nFILE_NAME('part.step','";
    const SUFFIX: &[u8] = b"',('author'),('org'),'pre','sys','none');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('P',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";

    fn step_with_timestamp(ts: &str) -> Vec<u8> {
        [PREFIX, ts.as_bytes(), SUFFIX].concat()
    }

    #[test]
    fn the_design_cache_budget_does_not_change_the_import_store() {
        let imports = ImportCache::new(PathBuf::from("imports"));
        let designs = imports.within("opened-designs").with_budget_mib(2048);
        assert_eq!(designs.budget, 2048 << 20);
        assert_eq!(designs.entry_limit(), 2000);
        assert_eq!(imports.budget, IMPORT_CACHE_BYTES);
        assert_eq!(imports.entry_limit(), MAX_ENTRIES);
    }

    #[test]
    fn key_ignores_the_file_name_timestamp() {
        let a = ImportCache::key(&step_with_timestamp("2026-12-06T14:12:52"), "part.step", &json!({}));
        let b = ImportCache::key(&step_with_timestamp("1999-01-02T03:04:05"), "part.step", &json!({}));
        assert_eq!(a, b, "a rebuild with only the FILE_NAME timestamp changed must hit the same import cache entry");
    }

    #[test]
    fn key_reacts_to_geometry_bytes() {
        let mut other = step_with_timestamp("2026-12-06T14:12:52");
        let i = other.iter().position(|b| *b == b'(').unwrap();
        other[i + 1] = b'#';
        let a = ImportCache::key(&step_with_timestamp("2026-12-06T14:12:52"), "part.step", &json!({}));
        let b = ImportCache::key(&other, "part.step", &json!({}));
        assert_ne!(a, b);
    }

    #[test]
    fn key_still_reacts_to_file_name_and_options() {
        let a = ImportCache::key(&step_with_timestamp("2026-12-06T14:12:52"), "part.step", &json!({}));
        let renamed = ImportCache::key(&step_with_timestamp("2026-12-06T14:12:52"), "other.step", &json!({}));
        assert_ne!(a, renamed);
        let with_option = ImportCache::key(&step_with_timestamp("2026-12-06T14:12:52"), "part.step", &json!({"y_up": true}));
        assert_ne!(a, with_option);
    }
}
