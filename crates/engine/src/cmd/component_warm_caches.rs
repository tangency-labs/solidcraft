//! Bottom-up model and display cache warming for linked design hierarchies (`component.warm_caches`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value;
use solidcraft_doc::{DesignLink, Document};
use solidcraft_io::{CacheStanding, DesignCacheStatus, DesignContainerReader};

use super::{forget_file_digests, link_refused};
use crate::cmd::design_link::{MAX_LINK_EDGES, MAX_LINK_SCAN_BYTES, absolute, inside_design_folder, link_target, located, real_file, resolve};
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
    depth: usize,
}

struct LinkAccess<'a> {
    own: Option<&'a str>,
    link_folders: &'a [PathBuf],
    linked_files: &'a BTreeSet<PathBuf>,
}

struct DiscoveryGraph<'a> {
    access: &'a LinkAccess<'a>,
    active_key: Option<&'a PathBuf>,
    visiting: HashSet<PathBuf>,
    visited: HashSet<PathBuf>,
    depths: HashMap<PathBuf, usize>,
    failed: HashSet<PathBuf>,
    refused_paths: HashSet<String>,
    edges: usize,
    scan_left: u64,
    post_order: Vec<DiscoveredDesign>,
}

impl<'a> DiscoveryGraph<'a> {
    fn new(access: &'a LinkAccess<'a>, active_key: Option<&'a PathBuf>) -> Self {
        Self {
            access,
            active_key,
            visiting: HashSet::new(),
            visited: HashSet::new(),
            depths: HashMap::new(),
            failed: HashSet::new(),
            refused_paths: HashSet::new(),
            edges: 0,
            scan_left: MAX_LINK_SCAN_BYTES,
            post_order: Vec::new(),
        }
    }
}

#[cfg(test)]
static WARM_FILE_READS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

fn note_file_read(path: &Path) {
    #[cfg(test)]
    WARM_FILE_READS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(path.to_path_buf());
    #[cfg(not(test))]
    let _ = path;
}

#[cfg(test)]
pub(super) fn take_file_reads_under(root: &Path) -> Vec<PathBuf> {
    let root = absolute(root);
    let mut guard = WARM_FILE_READS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut ours = Vec::new();
    guard.retain(|p| {
        if absolute(p).starts_with(&root) {
            ours.push(p.clone());
            false
        } else {
            true
        }
    });
    ours
}

fn folder_allows(path: &Path, folder: &Path) -> bool {
    let candidate = real_file(folder).unwrap_or_else(|| absolute(folder));
    if path.starts_with(&candidate) || path.starts_with(absolute(folder)) {
        return true;
    }
    #[cfg(windows)]
    {
        let strip = |p: &Path| {
            let s = p.to_string_lossy();
            match s.strip_prefix(r"\\?\") {
                Some(rest) if matches!(rest.as_bytes(), [d, b':', b'\\', ..] if d.is_ascii_alphabetic()) => PathBuf::from(rest),
                _ => p.to_path_buf(),
            }
        };
        let p_norm = strip(&absolute(path));
        let f_norm = strip(&absolute(folder));
        if !f_norm.as_os_str().is_empty() && f_norm.is_absolute() {
            let mut pi = p_norm.components();
            let mut fi = f_norm.components();
            loop {
                match (pi.next(), fi.next()) {
                    (_, None) => return true,
                    (Some(a), Some(b)) if a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) => {}
                    _ => break,
                }
            }
        }
    }
    false
}

/// Folder authorization matching `linked_source::update_changed` and command-level folder checks:
/// only links inside the open design's folder or an explicitly allowed folder (or file selected in
/// this session) may be read or rewritten at any link level.
fn folder_refusal(access: &LinkAccess<'_>, file: &Path) -> Option<String> {
    let target = link_target(file);
    if access.linked_files.contains(&target) {
        return None;
    }
    let consented = |p: &Path| inside_design_folder(access.own, p) || access.link_folders.iter().any(|folder| folder_allows(p, folder));
    if !consented(&target) {
        return Some(format!(
            "{}: this file is outside the design's folder and its folder is not allowed yet (Preferences, General)",
            file.display()
        ));
    }
    if let Some(real) = real_file(file)
        && real != target
        && !consented(&real)
    {
        return Some(format!(
            "{}: this file is outside the design's folder and its folder is not allowed yet (Preferences, General)",
            file.display()
        ));
    }
    None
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

fn record_network_skip(path: String, state: &mut WarmState, graph: &mut DiscoveryGraph<'_>) {
    if graph.refused_paths.insert(path.clone()) {
        state.skipped.push(WarmCacheSkipped { path, reason: "network path".into() });
    }
}

fn discover_design(from: Option<&str>, shown: String, abs: PathBuf, state: &mut WarmState, graph: &mut DiscoveryGraph<'_>) -> Option<usize> {
    if is_cancelled() {
        return None;
    }
    let key = canonical_key(&abs);
    if graph.active_key == Some(&key) || graph.visiting.contains(&key) {
        state.warnings.push(format!("dependency cycle detected at {shown}; skipping back-edge"));
        return None;
    }
    if graph.visited.contains(&key) {
        return graph.depths.get(&key).copied();
    }
    if graph.failed.contains(&key) {
        return None;
    }
    if graph.edges >= MAX_LINK_EDGES {
        state.warnings.push(format!("link traversal stopped after {MAX_LINK_EDGES} edges at {shown}"));
        return None;
    }
    graph.edges += 1;
    graph.visiting.insert(key.clone());

    note_file_read(&abs);
    let links = match solidcraft_io::read_design_link_paths_file(&shown, from, &mut graph.scan_left) {
        Ok(Some(links)) => links,
        Ok(None) => {
            state.warnings.push(format!("link inspection budget exceeded before {shown}"));
            graph.visiting.remove(&key);
            graph.failed.insert(key);
            return None;
        }
        Err(e) => {
            state.errors.push(WarmCacheError { path: shown, error: e.to_string() });
            graph.visiting.remove(&key);
            graph.failed.insert(key);
            return None;
        }
    };

    let mut max_child_depth: Option<usize> = None;
    for raw in links {
        if raw.is_empty() {
            continue;
        }
        if solidcraft_io::vfs::remote(&raw).is_some() {
            record_network_skip(raw, state, graph);
            continue;
        }
        let resolved = resolve(Some(&shown), &raw);
        let resolved_str = resolved.to_string_lossy();
        if solidcraft_io::vfs::remote(&resolved_str).is_some() {
            record_network_skip(resolved_str.into_owned(), state, graph);
            continue;
        }
        if let Err(err) = link_refused(Some(&shown), &raw) {
            record_refused_link(&raw, &err, state, graph);
            continue;
        }
        let child_abs = absolute(&resolved);
        let child_shown = child_abs.to_string_lossy().into_owned();
        if !solidcraft_io::is_design_path(&child_shown) {
            continue;
        }
        if let Some(reason) = folder_refusal(graph.access, &resolved) {
            record_refused_link(&child_shown, &EngineError::Other(reason), state, graph);
            continue;
        }
        if let Some(child_depth) = discover_design(Some(&shown), child_shown, child_abs, state, graph) {
            max_child_depth = Some(max_child_depth.map_or(child_depth, |d| d.max(child_depth)));
        }
    }

    let depth = max_child_depth.map_or(0, |d| d + 1);
    graph.visiting.remove(&key);
    graph.visited.insert(key.clone());
    graph.depths.insert(key, depth);
    graph.post_order.push(DiscoveredDesign { shown, abs, depth });
    Some(depth)
}

fn prepare_doc_for_cache(mut doc: Document, path: &str) -> Document {
    located(&mut doc, Some(path));
    let _ = std::mem::take(&mut doc.visibility);
    let _ = std::mem::take(&mut doc.linked_bodies_left_out);
    doc
}

/// Wait for asynchronous feature and import SMLib checks on `part` to finish and re-evaluate if
/// settled heals require it so [`Model::saved`] does not skip cache generation.
fn settle_model_checks(part: &mut Session, doc: &Document) -> bool {
    loop {
        if is_cancelled() {
            return false;
        }
        let mut reevaluate = part.model.settle_feature_checks(true);
        if is_cancelled() {
            return false;
        }
        let pending_imports: Vec<_> = part.model.results.iter().filter_map(|r| r.import_report.clone()).filter(|rep| rep.checking()).collect();
        for report in pending_imports {
            if is_cancelled() || report.settled().is_none() {
                return false;
            }
        }
        if part.model.settle_import_checks() {
            reevaluate = true;
        }
        if !reevaluate {
            return !is_cancelled();
        }
        if is_cancelled() {
            return false;
        }
        part.model.evaluate(doc);
    }
}

fn evaluate_saved_model(
    doc: Document,
    path: &str,
    validation: solidcraft_kernel::Validation,
) -> std::result::Result<solidcraft_doc::SavedModel, (bool, String)> {
    let doc_for_cache = prepare_doc_for_cache(doc, path);
    let (mut part, _repairs) = Session::opened_at_validating_with_repairs(doc_for_cache.clone(), None, Some(path), validation);
    if !settle_model_checks(&mut part, &doc_for_cache) {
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

enum WriteStop {
    Skip(String),
    Error(String),
    Cancelled,
}

fn write_updated_caches(
    shown: &str,
    abs: &Path,
    bytes: &[u8],
    preview: Option<&solidcraft_io::DesignPreview>,
    saved: &solidcraft_doc::SavedModel,
    generate_preview: bool,
    current: bool,
) -> std::result::Result<bool, WriteStop> {
    solidcraft_io::take_last_cache_refusal();
    let updated = match solidcraft_io::update_design_container_caches(bytes, preview, Some(saved), generate_preview) {
        Ok(Some(updated)) => updated,
        Ok(None) => {
            let reason = solidcraft_io::take_last_cache_refusal().unwrap_or_else(|| "model cache exceeded container budget".into());
            return Err(WriteStop::Skip(reason));
        }
        Err(_) if is_cancelled() => return Err(WriteStop::Cancelled),
        Err(e) => return Err(WriteStop::Error(e.to_string())),
    };
    // Only a stored preview was missing, and none fits: the file would gain nothing.
    if current && !DesignContainerReader::from_written_bytes(&updated).is_ok_and(|mut r| r.stored_preview().is_some()) {
        return Ok(false);
    }
    solidcraft_io::vfs::check(shown).map_err(|e| WriteStop::Error(e.to_string()))?;
    let still = || -> std::io::Result<()> {
        if is_cancelled() {
            return Err(solidcraft_io::safe_write::cancelled_error());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let stop = |why: &str| Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, why.to_owned()));
            if solidcraft_io::design_lock::held_elsewhere(abs, solidcraft_io::design_lock::now_secs()).is_some() {
                return stop("locked by another SolidCraft process");
            }
            // A file that cannot be read now (gone, or held by a program writing it) is not the one read.
            if !std::fs::read(abs).is_ok_and(|disk| disk == bytes) {
                return stop("file changed on disk while warming");
            }
        }
        Ok(())
    };
    let stamp = solidcraft_io::safe_write::rewrite_design_if(abs, &updated, still).map_err(|e| {
        if is_cancelled() {
            WriteStop::Cancelled
        } else if e.kind() == std::io::ErrorKind::WouldBlock {
            WriteStop::Skip(e.to_string())
        } else if e.kind() == std::io::ErrorKind::PermissionDenied || solidcraft_io::safe_write::is_write_denied(&e) {
            WriteStop::Skip("read-only file".into())
        } else {
            WriteStop::Error(e.to_string())
        }
    })?;
    if let Some(after) = stamp {
        solidcraft_io::design_lock::note_cache_rewrite(abs, bytes, after);
    }
    Ok(true)
}

enum WarmOutcome {
    Cached(String),
    AlreadyCurrent(String),
    Skipped(WarmCacheSkipped),
    Error(WarmCacheError),
    Cancelled,
}

fn outcome_for(path: String, skip: bool, message: String) -> WarmOutcome {
    if skip { WarmOutcome::Skipped(WarmCacheSkipped { path, reason: message }) } else { WarmOutcome::Error(WarmCacheError { path, error: message }) }
}

fn push_outcome(path: String, skip: bool, message: String, state: &mut WarmState) {
    if skip {
        state.skipped.push(WarmCacheSkipped { path, reason: message });
    } else {
        state.errors.push(WarmCacheError { path, error: message });
    }
}

fn warm_dependency_one(
    entry: &DiscoveredDesign,
    validation: solidcraft_kernel::Validation,
    generate_preview: bool,
    complete_preview: bool,
) -> WarmOutcome {
    if is_cancelled() {
        return WarmOutcome::Cancelled;
    }
    let shown = entry.shown.clone();
    if let Err(e) = solidcraft_io::vfs::check(&shown) {
        return WarmOutcome::Error(WarmCacheError { path: shown, error: e.to_string() });
    }
    note_file_read(&entry.abs);
    let bytes = match solidcraft_io::limits::read(&shown, solidcraft_io::limits::Kind::Design) {
        Ok(bytes) => bytes,
        Err(e) => return WarmOutcome::Error(WarmCacheError { path: shown, error: e.to_string() }),
    };
    if !solidcraft_io::is_design_container(&bytes) {
        return WarmOutcome::Skipped(WarmCacheSkipped { path: shown, reason: "plain JSON design has no container cache".into() });
    }
    let mut reader = match DesignContainerReader::new(Cursor::new(&bytes[..])) {
        Ok(reader) => reader,
        Err(e) => return WarmOutcome::Error(WarmCacheError { path: shown, error: e.to_string() }),
    };
    match reader.is_drawing() {
        Ok(true) => return WarmOutcome::Skipped(WarmCacheSkipped { path: shown, reason: "drawing files have no design model cache".into() }),
        Ok(false) => {}
        Err(e) => return WarmOutcome::Error(WarmCacheError { path: shown, error: e.to_string() }),
    }
    if reader.has_provenance() {
        return WarmOutcome::Skipped(WarmCacheSkipped { path: shown, reason: "signed container".into() });
    }
    let current = reader.cache_standing() == Some(CacheStanding::Current);
    if current && (!complete_preview || reader.stored_preview().is_some()) {
        return WarmOutcome::AlreadyCurrent(shown);
    }
    if let Err((skip, msg)) = check_writable_target(&shown, &entry.abs) {
        return outcome_for(shown, skip, msg);
    }
    let doc = match reader.read_document() {
        Ok(doc) => doc,
        Err(e) => return WarmOutcome::Error(WarmCacheError { path: shown, error: e.to_string() }),
    };
    if doc.linked_bodies_left_out && !doc.links.is_empty() {
        return WarmOutcome::Skipped(WarmCacheSkipped { path: shown, reason: "saved without linked bodies".into() });
    }
    if doc.features.is_empty() {
        return WarmOutcome::Skipped(WarmCacheSkipped { path: shown, reason: "design has no features to cache".into() });
    }
    let saved = match evaluate_saved_model(doc, &shown, validation) {
        Ok(saved) => saved,
        Err((skip, msg)) => return outcome_for(shown, skip, msg),
    };
    if is_cancelled() {
        return WarmOutcome::Cancelled;
    }
    match write_updated_caches(&shown, &entry.abs, &bytes, None, &saved, generate_preview, current) {
        Ok(true) => WarmOutcome::Cached(shown),
        Ok(false) => WarmOutcome::AlreadyCurrent(shown),
        Err(WriteStop::Skip(msg)) => outcome_for(shown, true, msg),
        Err(WriteStop::Error(msg)) => outcome_for(shown, false, msg),
        Err(WriteStop::Cancelled) => WarmOutcome::Cancelled,
    }
}

fn warm_active_design(
    s: &mut Session,
    validation: solidcraft_kernel::Validation,
    generate_preview: bool,
    complete_preview: bool,
    state: &mut WarmState,
) {
    let Some(active_raw) = s.path.clone() else {
        return;
    };
    if solidcraft_io::vfs::remote(&active_raw).is_some() {
        state.skipped.push(WarmCacheSkipped { path: active_raw, reason: "network path".into() });
        return;
    }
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
    note_file_read(&abs);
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
    let current = reader.cache_standing() == Some(CacheStanding::Current);
    if current && (!complete_preview || reader.stored_preview().is_some()) {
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
        if is_cancelled() {
            return;
        }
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

    if is_cancelled() {
        return;
    }
    match write_updated_caches(&shown, &abs, &bytes, preview.as_ref(), &saved, generate_preview, current) {
        Ok(true) => {
            forget_file_digests(None);
            state.cached.push(shown);
        }
        Ok(false) => state.already_current.push(shown),
        Err(WriteStop::Skip(msg)) => push_outcome(shown, true, msg, state),
        Err(WriteStop::Error(msg)) => push_outcome(shown, false, msg, state),
        Err(WriteStop::Cancelled) => {}
    }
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

fn collect_discovered_designs(access: &LinkAccess<'_>, links: &BTreeMap<u64, DesignLink>, state: &mut WarmState) -> Vec<DiscoveredDesign> {
    let active_key = access.own.filter(|p| solidcraft_io::vfs::remote(p).is_none()).map(|p| canonical_key(&absolute(Path::new(p))));
    let mut graph = DiscoveryGraph::new(access, active_key.as_ref());

    for link in links.values() {
        if link.path.is_empty() || link.importer.is_some() || link.step_names.is_some() {
            continue;
        }
        if solidcraft_io::vfs::remote(&link.path).is_some() {
            record_network_skip(link.path.clone(), state, &mut graph);
            continue;
        }
        let resolved = resolve(access.own, &link.path);
        let resolved_str = resolved.to_string_lossy();
        if solidcraft_io::vfs::remote(&resolved_str).is_some() {
            record_network_skip(resolved_str.into_owned(), state, &mut graph);
            continue;
        }
        if let Err(err) = link_refused(access.own, &link.path) {
            record_refused_link(&link.path, &err, state, &mut graph);
            continue;
        }
        let abs = absolute(&resolved);
        let shown = abs.to_string_lossy().into_owned();
        if !solidcraft_io::is_design_path(&shown) {
            continue;
        }
        if let Some(reason) = folder_refusal(access, &resolved) {
            record_refused_link(&shown, &EngineError::Other(reason), state, &mut graph);
            continue;
        }
        discover_design(access.own, shown, abs, state, &mut graph);
    }

    graph.post_order
}

/// Fast read-only recursive inspection of the active session's linked `.sc` dependencies.
pub fn inspect_linked_caches(s: &Session) -> LinkedCacheSummary {
    let access = LinkAccess { own: s.path.as_deref(), link_folders: &s.plugin_state.link_folders, linked_files: &s.plugin_state.linked_files };
    let mut state = WarmState::default();
    let discovered = collect_discovered_designs(&access, &s.doc.links, &mut state);
    let mut summary = LinkedCacheSummary::default();

    for entry in discovered {
        if is_cancelled() {
            break;
        }
        summary.total_linked += 1;
        note_file_read(&entry.abs);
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

fn wave_workers(depth: usize, wave_len: usize) -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (depth, wave_len);
        1
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let cap = if depth == 0 { std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(2, 6)) } else { 2 };
        cap.min(wave_len).max(1)
    }
}

fn warm_waves(
    discovered: Vec<DiscoveredDesign>,
    validation: solidcraft_kernel::Validation,
    generate_preview: bool,
    complete_preview: bool,
    state: &mut WarmState,
) -> bool {
    let total_deps = discovered.len();
    let max_depth = discovered.iter().map(|entry| entry.depth).max().unwrap_or(0);
    let mut waves: Vec<Vec<DiscoveredDesign>> = (0..=max_depth).map(|_| Vec::new()).collect();
    for entry in discovered {
        waves[entry.depth].push(entry);
    }

    let progress = solidcraft_doc::progress::current();
    let watch = solidcraft_kernel::watch::current();
    let allowed_hosts = solidcraft_io::vfs::current_allowed_hosts();
    let scope = solidcraft_io::vfs::current_scope();
    let done = AtomicUsize::new(0);
    let cancelled_any = AtomicBool::new(false);

    for (depth, wave) in waves.into_iter().enumerate() {
        if wave.is_empty() {
            continue;
        }
        if is_cancelled() {
            cancelled_any.store(true, Ordering::Relaxed);
            break;
        }
        let workers = wave_workers(depth, wave.len());
        let outcomes = solidcraft_kernel::map_on_threads(&wave, workers, |entry| -> WarmOutcome {
            let run = || {
                if is_cancelled() {
                    cancelled_any.store(true, Ordering::Relaxed);
                    return WarmOutcome::Cancelled;
                }
                let item_name = entry.abs.file_name().map_or_else(|| entry.shown.clone(), |n| n.to_string_lossy().into_owned());
                let idx = done.fetch_add(1, Ordering::Relaxed).min(total_deps.saturating_sub(1));
                solidcraft_doc::progress::item(Some((&item_name, idx, total_deps)));
                let outcome = warm_dependency_one(entry, validation, generate_preview, complete_preview);
                if matches!(outcome, WarmOutcome::Cancelled) {
                    cancelled_any.store(true, Ordering::Relaxed);
                }
                outcome
            };
            solidcraft_io::vfs::scoped(scope.clone(), || {
                solidcraft_io::vfs::allowing_hosts(&allowed_hosts, || {
                    solidcraft_doc::progress::watch_nested(progress.clone(), || match watch.as_ref() {
                        Some(w) => solidcraft_kernel::watch::watching(Arc::clone(w), run),
                        None => run(),
                    })
                })
            })
        });
        let mut wave_cached = false;
        for (entry, outcome) in wave.iter().zip(outcomes) {
            match outcome {
                Some(WarmOutcome::Cached(path)) => {
                    wave_cached = true;
                    state.cached.push(path);
                }
                Some(WarmOutcome::AlreadyCurrent(path)) => state.already_current.push(path),
                Some(WarmOutcome::Skipped(skip)) => state.skipped.push(skip),
                Some(WarmOutcome::Error(err)) => state.errors.push(err),
                Some(WarmOutcome::Cancelled) => cancelled_any.store(true, Ordering::Relaxed),
                None => {
                    if is_cancelled() {
                        cancelled_any.store(true, Ordering::Relaxed);
                    } else {
                        state.errors.push(WarmCacheError { path: entry.shown.clone(), error: "cache warming worker panicked".into() });
                    }
                }
            }
        }
        if wave_cached {
            forget_file_digests(None);
        }
        if cancelled_any.load(Ordering::Relaxed) {
            break;
        }
    }
    solidcraft_doc::progress::item(None);
    cancelled_any.load(Ordering::Relaxed)
}

/// Recursively discover linked `.sc` dependencies bottom-up and populate missing or stale
/// model/preview caches without altering authoritative document content or session dirty state.
pub(super) fn warm_caches(s: &mut Session, p: &Value) -> Result<Value> {
    let params: WarmCachesParams = crate::schema::read(CMD, p)?;
    let include_active = params.include_active.unwrap_or(true);
    let generate_preview = params.preview.unwrap_or(true);
    let validation = s.validation();

    let access = LinkAccess { own: s.path.as_deref(), link_folders: &s.plugin_state.link_folders, linked_files: &s.plugin_state.linked_files };
    let mut state = WarmState::default();
    let discovered = collect_discovered_designs(&access, &s.doc.links, &mut state);
    // Also when it was cancelled while the linked files were looked for, which lists none to warm.
    let mut cancelled = warm_waves(discovered, validation, generate_preview, generate_preview, &mut state) || is_cancelled();
    if include_active && !cancelled {
        warm_active_design(s, validation, generate_preview, generate_preview, &mut state);
        cancelled = is_cancelled();
    }
    if cancelled {
        state.warnings.push("cache warming cancelled".into());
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
