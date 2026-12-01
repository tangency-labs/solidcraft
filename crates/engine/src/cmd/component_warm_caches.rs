//! Bottom-up model and display cache warming for linked design hierarchies (`component.warm_caches`).

use std::collections::{BTreeMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_doc::{DesignLink, Document};
use solidcraft_io::{CacheStanding, DesignCacheStatus, DesignContainerReader};

use super::{forget_file_digests, link_refused};
use crate::cmd::design_link::{MAX_LINK_EDGES, MAX_LINK_SCAN_BYTES, absolute, located, real_file, resolve};
use crate::cmd::file::saved_preview;
use crate::params::bad;
use crate::schema::component_link::{WarmCacheError, WarmCacheSkipped, WarmCachesParams, WarmCachesResult};
use crate::{EngineError, Result, Session};

const CMD: &str = "component.warm_caches";

#[derive(Default)]
struct WarmState {
    cached: Vec<String>,
    already_current: Vec<String>,
    skipped: Vec<WarmCacheSkipped>,
    errors: Vec<WarmCacheError>,
    warnings: Vec<String>,
}

struct DiscoveredDesign {
    shown: String,
    abs: PathBuf,
}

struct DiscoveryGraph<'a> {
    active_key: Option<&'a PathBuf>,
    visiting: HashSet<PathBuf>,
    visited: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
    refused_paths: HashSet<String>,
    edges: usize,
    scan_left: u64,
    post_order: Vec<DiscoveredDesign>,
}

impl<'a> DiscoveryGraph<'a> {
    fn new(active_key: Option<&'a PathBuf>) -> Self {
        Self {
            active_key,
            visiting: HashSet::new(),
            visited: HashSet::new(),
            failed: HashSet::new(),
            refused_paths: HashSet::new(),
            edges: 0,
            scan_left: MAX_LINK_SCAN_BYTES,
            post_order: Vec::new(),
        }
    }
}

fn is_cancelled() -> bool {
    solidcraft_doc::progress::cancelled() || solidcraft_kernel::watch::cancelled()
}

fn canonical_key(abs: &Path) -> PathBuf {
    real_file(abs).unwrap_or_else(|| abs.to_path_buf())
}

fn is_path_readonly(path: &Path) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
    }
}

fn check_writable_target(shown: &str, abs: &Path) -> std::result::Result<(), (bool, String)> {
    solidcraft_io::vfs::check(shown).map_err(|e| (false, e.to_string()))?;
    if is_path_readonly(abs) {
        return Err((true, "read-only file".into()));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let target = solidcraft_io::safe_write::atomic_write_path(abs).map_err(|e| {
            let denied = e.kind() == std::io::ErrorKind::PermissionDenied || solidcraft_io::safe_write::is_write_denied(&e);
            (denied, if denied { "read-only file".into() } else { e.to_string() })
        })?;
        let target_shown = target.to_string_lossy();
        solidcraft_io::vfs::check(&target_shown).map_err(|e| (false, e.to_string()))?;
        if target != abs && is_path_readonly(&target) {
            return Err((true, "read-only file".into()));
        }
        if solidcraft_io::design_lock::held_elsewhere(abs, solidcraft_io::design_lock::now_secs()).is_some() {
            return Err((true, "locked by another SolidCraft process".into()));
        }
    }
    Ok(())
}

fn record_refused_link(raw: &str, err: &EngineError, state: &mut WarmState, graph: &mut DiscoveryGraph<'_>) {
    if graph.refused_paths.insert(raw.to_string()) {
        state.errors.push(WarmCacheError { path: raw.to_string(), error: err.to_string() });
    }
}

fn discover_design(from: Option<&str>, shown: String, abs: PathBuf, state: &mut WarmState, graph: &mut DiscoveryGraph<'_>) {
    if is_cancelled() {
        return;
    }
    let key = canonical_key(&abs);
    if graph.active_key == Some(&key) || graph.visiting.contains(&key) {
        state.warnings.push(format!("dependency cycle detected at {shown}; skipping back-edge"));
        return;
    }
    if graph.visited.contains(&key) || graph.failed.contains(&key) {
        return;
    }
    if graph.edges >= MAX_LINK_EDGES {
        state.warnings.push(format!("link traversal stopped after {MAX_LINK_EDGES} edges at {shown}"));
        return;
    }
    graph.edges += 1;
    graph.visiting.insert(key.clone());

    let links = match solidcraft_io::read_design_link_paths_file(&shown, from, &mut graph.scan_left) {
        Ok(Some(links)) => links,
        Ok(None) => {
            state.warnings.push(format!("link inspection budget exceeded before {shown}"));
            graph.visiting.remove(&key);
            graph.failed.insert(key);
            return;
        }
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            graph.visiting.remove(&key);
            graph.failed.insert(key);
            return;
        }
    };

    for raw in links {
        if raw.is_empty() {
            continue;
        }
        if let Err(err) = link_refused(Some(&shown), &raw) {
            record_refused_link(&raw, &err, state, graph);
            continue;
        }
        let child_abs = absolute(&resolve(Some(&shown), &raw));
        let child_shown = child_abs.to_string_lossy().into_owned();
        if !solidcraft_io::is_design_path(&child_shown) {
            continue;
        }
        discover_design(Some(&shown), child_shown, child_abs, state, graph);
    }

    graph.visiting.remove(&key);
    graph.visited.insert(key);
    graph.post_order.push(DiscoveredDesign { shown, abs });
}

fn prepare_doc_for_cache(mut doc: Document, path: &str) -> Document {
    located(&mut doc, Some(path));
    let _ = std::mem::take(&mut doc.visibility);
    let _ = std::mem::take(&mut doc.linked_bodies_left_out);
    doc
}

fn evaluate_saved_model(
    doc: Document,
    path: &str,
    validation: solidcraft_kernel::Validation,
) -> std::result::Result<solidcraft_doc::SavedModel, (bool, String)> {
    let doc_for_cache = prepare_doc_for_cache(doc, path);
    let (part, _repairs) = Session::opened_at_validating_with_repairs(doc_for_cache.clone(), None, Some(path), validation);
    if is_cancelled() {
        return Err((true, "cancelled".into()));
    }
    if let Some(saved) = part.model.saved(&doc_for_cache) {
        return Ok(saved);
    }
    if let Some(reason) = part.model.cache_skip_reason(&doc_for_cache) {
        return Err((true, reason.to_string()));
    }
    if let Some(err) = part.model.results.iter().find_map(|r| r.error.as_deref()) {
        return Err((false, format!("feature evaluation failed: {err}")));
    }
    if part.model.state().bodies.is_empty() {
        return Err((true, "no solid bodies to cache".into()));
    }
    Err((true, "model cache is not eligible for the saved document".into()))
}

fn write_updated_caches(
    shown: &str,
    abs: &Path,
    bytes: &[u8],
    preview: Option<&solidcraft_io::DesignPreview>,
    saved: &solidcraft_doc::SavedModel,
    generate_preview: bool,
) -> std::result::Result<bool, (bool, String)> {
    solidcraft_io::take_last_cache_refusal();
    let updated = match solidcraft_io::update_design_container_caches(bytes, preview, Some(saved), generate_preview) {
        Ok(Some(updated)) => updated,
        Ok(None) => {
            let reason = solidcraft_io::take_last_cache_refusal().unwrap_or_else(|| "model cache exceeded container budget".into());
            return Err((true, reason));
        }
        Err(e) => return Err((false, e.to_string())),
    };
    solidcraft_io::vfs::check(shown).map_err(|e| (false, e.to_string()))?;
    solidcraft_io::write_atomic(abs, &updated, false).map_err(|e| {
        let denied = e.kind() == std::io::ErrorKind::PermissionDenied || solidcraft_io::safe_write::is_write_denied(&e);
        (denied, if denied { "read-only file".into() } else { e.to_string() })
    })?;
    forget_file_digests();
    Ok(true)
}

fn push_outcome(path: String, skip: bool, message: String, state: &mut WarmState) {
    if skip {
        state.skipped.push(WarmCacheSkipped { path, reason: message });
    } else {
        state.errors.push(WarmCacheError { path, error: message });
    }
}

fn warm_dependency(entry: DiscoveredDesign, validation: solidcraft_kernel::Validation, generate_preview: bool, state: &mut WarmState) {
    let shown = entry.shown;
    if let Err(e) = solidcraft_io::vfs::check(&shown) {
        state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
        return;
    }
    let bytes = match solidcraft_io::limits::read(&shown, solidcraft_io::limits::Kind::Design) {
        Ok(bytes) => bytes,
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    };
    if !solidcraft_io::is_design_container(&bytes) {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "plain JSON design has no container cache".into() });
        return;
    }
    let mut reader = match DesignContainerReader::new(Cursor::new(&bytes[..])) {
        Ok(reader) => reader,
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    };
    match reader.is_drawing() {
        Ok(true) => {
            state.skipped.push(WarmCacheSkipped { path: shown, reason: "drawing files have no design model cache".into() });
            return;
        }
        Ok(false) => {}
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    }
    if reader.has_provenance() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "signed container".into() });
        return;
    }
    if reader.cache_standing() == Some(CacheStanding::Current) {
        state.already_current.push(shown);
        return;
    }
    if let Err((skip, msg)) = check_writable_target(&shown, &entry.abs) {
        push_outcome(shown, skip, msg, state);
        return;
    }
    let doc = match reader.read_document() {
        Ok(doc) => doc,
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    };
    if doc.linked_bodies_left_out && !doc.links.is_empty() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "saved without linked bodies".into() });
        return;
    }
    if doc.features.is_empty() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "design has no features to cache".into() });
        return;
    }
    let saved = match evaluate_saved_model(doc, &shown, validation) {
        Ok(saved) => saved,
        Err((skip, msg)) => {
            push_outcome(shown, skip, msg, state);
            return;
        }
    };
    if let Err((skip, msg)) = write_updated_caches(&shown, &entry.abs, &bytes, None, &saved, generate_preview) {
        push_outcome(shown, skip, msg, state);
        return;
    }
    state.cached.push(shown);
}

fn warm_active_design(s: &mut Session, validation: solidcraft_kernel::Validation, generate_preview: bool, state: &mut WarmState) {
    let Some(active_raw) = s.path.clone() else {
        return;
    };
    let abs = absolute(Path::new(&active_raw));
    let shown = abs.to_string_lossy().into_owned();
    if !solidcraft_io::is_design_path(&shown) {
        return;
    }
    if s.is_dirty() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "active design has unsaved changes".into() });
        return;
    }
    if let Err(e) = solidcraft_io::vfs::check(&shown) {
        state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
        return;
    }
    let bytes = match solidcraft_io::limits::read(&shown, solidcraft_io::limits::Kind::Design) {
        Ok(bytes) => bytes,
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    };
    if !solidcraft_io::is_design_container(&bytes) {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "plain JSON design has no container cache".into() });
        return;
    }
    let mut reader = match DesignContainerReader::new(Cursor::new(&bytes[..])) {
        Ok(reader) => reader,
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    };
    match reader.is_drawing() {
        Ok(true) => {
            state.skipped.push(WarmCacheSkipped { path: shown, reason: "drawing files have no design model cache".into() });
            return;
        }
        Ok(false) => {}
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    }
    if reader.has_provenance() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "signed container".into() });
        return;
    }
    if reader.cache_standing() == Some(CacheStanding::Current) {
        state.already_current.push(shown);
        return;
    }
    if s.read_only {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "read-only file".into() });
        return;
    }
    if s.disk_changed() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "file changed on disk since opened".into() });
        return;
    }
    if let Err((skip, msg)) = check_writable_target(&shown, &abs) {
        push_outcome(shown, skip, msg, state);
        return;
    }
    if !s.linked_bodies && !s.doc.links.is_empty() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "saved without linked bodies".into() });
        return;
    }
    if s.doc.features.is_empty() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "design has no features to cache".into() });
        return;
    }
    if s.active_sketch.is_some() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "a sketch is being edited".into() });
        return;
    }
    if !s.pending_moves.is_empty() {
        state.skipped.push(WarmCacheSkipped { path: shown, reason: "temporary component placements are active".into() });
        return;
    }

    let disk_doc = match reader.read_document() {
        Ok(doc) => doc,
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            return;
        }
    };
    let doc_for_cache = prepare_doc_for_cache(disk_doc.clone(), &shown);
    let (saved, preview) = if let Some(saved) = s.model.saved(&doc_for_cache) {
        let preview = if generate_preview { saved_preview(s) } else { None };
        (saved, preview)
    } else {
        let saved = match evaluate_saved_model(disk_doc, &shown, validation) {
            Ok(saved) => saved,
            Err((skip, msg)) => {
                push_outcome(shown, skip, msg, state);
                return;
            }
        };
        (saved, None)
    };

    if let Err((skip, msg)) = write_updated_caches(&shown, &abs, &bytes, preview.as_ref(), &saved, generate_preview) {
        push_outcome(shown, skip, msg, state);
        return;
    }
    s.disk = solidcraft_io::design_lock::stamp(&active_raw);
    state.cached.push(shown);
}

/// Summary of reachable linked `.sc` dependencies' container cache status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkedCacheSummary {
    /// Distinct reachable `.sc` dependency files discovered across the linked DAG.
    pub total_linked: usize,
    /// Reachable `.sc` dependency files that are cache-eligible, writable, and lack a current cache.
    pub needs_cache: usize,
    /// Reachable `.sc` dependency files that already carry a valid current cache for this build.
    pub already_current: usize,
}

fn collect_discovered_designs(design_path: Option<&str>, links: &BTreeMap<u64, DesignLink>, state: &mut WarmState) -> Vec<DiscoveredDesign> {
    let active_key = design_path.map(|p| canonical_key(&absolute(Path::new(p))));
    let mut graph = DiscoveryGraph::new(active_key.as_ref());

    for link in links.values() {
        if link.path.is_empty() || link.importer.is_some() || link.step_names.is_some() {
            continue;
        }
        if let Err(err) = link_refused(design_path, &link.path) {
            record_refused_link(&link.path, &err, state, &mut graph);
            continue;
        }
        let abs = absolute(&resolve(design_path, &link.path));
        let shown = abs.to_string_lossy().into_owned();
        if !solidcraft_io::is_design_path(&shown) {
            continue;
        }
        discover_design(design_path, shown, abs, state, &mut graph);
    }

    graph.post_order
}

/// Fast read-only recursive inspection of linked `.sc` dependencies from a design's path and link
/// table. Runs metadata/header checks only without B-rep decoding or evaluation, and is safe to call
/// on a background thread without borrowing `Session`.
pub fn inspect_linked_caches_from_links(design_path: Option<&str>, links: &BTreeMap<u64, DesignLink>) -> LinkedCacheSummary {
    let mut state = WarmState::default();
    let discovered = collect_discovered_designs(design_path, links, &mut state);
    let mut summary = LinkedCacheSummary::default();

    for entry in discovered {
        if is_cancelled() {
            break;
        }
        summary.total_linked += 1;
        match solidcraft_io::inspect_design_cache_status(&entry.shown) {
            Ok(DesignCacheStatus::Current) => summary.already_current += 1,
            Ok(DesignCacheStatus::NeedsWarm) => {
                if check_writable_target(&entry.shown, &entry.abs).is_ok() {
                    summary.needs_cache += 1;
                }
            }
            Ok(DesignCacheStatus::Ineligible) | Err(_) => {}
        }
    }

    summary
}

/// Fast read-only recursive inspection of the active session's linked `.sc` dependencies.
pub fn inspect_linked_caches(s: &Session) -> LinkedCacheSummary {
    inspect_linked_caches_from_links(s.path.as_deref(), &s.doc.links)
}

/// Recursively discover linked `.sc` dependencies bottom-up and populate missing or stale
/// model/preview caches without altering authoritative document content or session dirty state.
pub(super) fn warm_caches(s: &mut Session, p: &Value) -> Result<Value> {
    let params: WarmCachesParams = crate::schema::read(CMD, p)?;
    let include_active = params.include_active.unwrap_or(true);
    let generate_preview = params.preview.unwrap_or(true);
    let validation = s.validation();

    let mut state = WarmState::default();
    let discovered = collect_discovered_designs(s.path.as_deref(), &s.doc.links, &mut state);
    let total_deps = discovered.len();

    for (idx, entry) in discovered.into_iter().enumerate() {
        if is_cancelled() {
            state.warnings.push("cache warming cancelled".into());
            break;
        }
        let item_name = entry.abs.file_name().map_or_else(|| entry.shown.clone(), |n| n.to_string_lossy().into_owned());
        solidcraft_doc::progress::item(Some((&item_name, idx, total_deps)));
        warm_dependency(entry, validation, generate_preview, &mut state);
    }
    solidcraft_doc::progress::item(None);

    if include_active && !is_cancelled() {
        warm_active_design(s, validation, generate_preview, &mut state);
    }

    let cached_count = state.cached.len();
    let already_current_count = state.already_current.len();
    let skipped_count = state.skipped.len();
    let error_count = state.errors.len();
    let total_count = cached_count + already_current_count + skipped_count + error_count;

    let reply = WarmCachesResult {
        cached: state.cached,
        already_current: state.already_current,
        skipped: state.skipped,
        errors: state.errors,
        warnings: state.warnings,
        cached_count,
        already_current_count,
        skipped_count,
        error_count,
        total_count,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}
