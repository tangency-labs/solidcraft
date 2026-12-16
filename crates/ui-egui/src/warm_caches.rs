//! Silent background cache warming for linked `.sc` assemblies (`warm_caches`).
//!
//! Opening an assembly never blocks on warming its linked `.sc` dependencies and never shows a
//! confirmation popup. Instead, once an interactive `.sc` open completes, a low-overhead
//! background thread inspects linked `.sc` container headers and quietly warms any writable
//! missing or stale caches bottom-up without mutating the open document, stealing focus, or
//! blocking interactive file operations.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::Value;
use solidcraft_engine::Session;
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::io::design_lock::FileStamp;
use solidcraft_engine::io::vfs::PathScope;
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_engine::warm_linked_caches_silently;

use crate::SolveApp;

struct BackgroundJob {
    session: u64,
    progress: Arc<Progress>,
    include_active: Arc<AtomicBool>,
    pre_disks: Vec<(u64, String, Option<FileStamp>)>,
    rx: Receiver<Vec<String>>,
}

impl Drop for BackgroundJob {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// Active silent background cache-warming jobs owned by [`SolveApp`].
#[derive(Default)]
pub(crate) struct BackgroundWarm {
    jobs: Vec<BackgroundJob>,
    started: Vec<u64>,
}

impl BackgroundWarm {
    /// Cancel every in-flight background warming job (called on shutdown / drop).
    pub(crate) fn cancel_all(&mut self) {
        for job in &self.jobs {
            job.progress.cancel();
        }
        self.jobs.clear();
    }

    /// Whether no silent background warming job is currently running.
    #[cfg(test)]
    pub(crate) fn idle(&self) -> bool {
        self.jobs.is_empty()
    }
}

fn canonical_path(path: &str) -> PathBuf {
    let p = Path::new(path);
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Start silent background cache warming for the active session after an interactive open.
pub(crate) fn start(app: &mut SolveApp, scope: Option<PathScope>) {
    if app.docs.quiet_open || app.session.doc.links.is_empty() {
        return;
    }
    if !app.session.path.as_deref().is_some_and(solidcraft_engine::io::is_design_path) {
        return;
    }
    let session = app.session.uid;
    let mut scratch = app.session.scratch();
    scratch.path.clone_from(&app.session.path);
    start_for(app, session, scratch, scope);
}

/// Start silent background cache warming for a specific open `session` uid using a scratch snapshot.
pub(crate) fn start_for(app: &mut SolveApp, session: u64, scratch: Session, scope: Option<PathScope>) {
    if app.docs.quiet_open || scratch.doc.links.is_empty() {
        return;
    }
    let Some(path) = scratch.path.as_deref() else {
        return;
    };
    if !solidcraft_engine::io::is_design_path(path) || solidcraft_engine::io::vfs::remote(path).is_some() {
        return;
    }
    if app.warm_caches.started.contains(&session) || app.warm_caches.jobs.iter().any(|j| j.session == session) {
        return;
    }

    #[cfg(target_arch = "wasm32")]
    {
        let _ = (scope, scratch);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut exclude = HashSet::new();
        let mut pre_disks = Vec::new();
        for open in crate::documents::open_sessions(app) {
            let Some(p) = open.path.as_deref() else { continue };
            if solidcraft_engine::io::vfs::remote(p).is_some() {
                continue;
            }
            if open.is_dirty() {
                exclude.insert(canonical_path(p));
            } else {
                pre_disks.push((open.uid, p.to_string(), open.disk));
            }
        }

        let progress = Arc::new(Progress::default());
        let include_active = Arc::new(AtomicBool::new(!scratch.is_dirty() && !scratch.read_only && scratch.active_sketch.is_none()));
        let worker_progress = Arc::clone(&progress);
        let worker_include_active = Arc::clone(&include_active);
        let scope = scope.or_else(|| app.docs.link_scope.clone()).or_else(solidcraft_engine::io::vfs::current_scope);
        let (tx, rx) = std::sync::mpsc::channel();

        let spawned = std::thread::Builder::new().name("warm-caches-bg".into()).spawn(move || {
            let cached = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let mut scratch = scratch;
                solidcraft_engine::io::vfs::scoped(scope, || {
                    solidcraft_engine::doc::progress::watch(worker_progress, || {
                        warm_linked_caches_silently(&mut scratch, &worker_include_active, &exclude)
                    })
                })
            }))
            .unwrap_or_default();
            let _ = tx.send(cached);
        });
        if spawned.is_ok() {
            app.warm_caches.started.push(session);
            app.warm_caches.jobs.push(BackgroundJob { session, progress, include_active, pre_disks, rx });
        }
    }
}

/// Poll in-flight silent background warming jobs, cancel jobs for closed tabs, and quietly refresh
/// disk stamps for clean open tabs whose files were warmed. Never draws UI or shows notifications.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if app.warm_caches.jobs.is_empty() && app.warm_caches.started.is_empty() {
        return;
    }

    let open_state: Vec<(u64, bool)> =
        crate::documents::open_sessions(app).into_iter().map(|s| (s.uid, s.is_dirty() || s.active_sketch.is_some())).collect();
    app.warm_caches.started.retain(|uid| open_state.iter().any(|(open_uid, _)| open_uid == uid));

    let mut completed = Vec::new();
    let mut i = 0;
    while i < app.warm_caches.jobs.len() {
        let uid = app.warm_caches.jobs[i].session;
        match open_state.iter().find(|(open_uid, _)| *open_uid == uid) {
            None => {
                // Tab closed: dropping BackgroundJob signals progress.cancel().
                app.warm_caches.jobs.remove(i);
                continue;
            }
            Some((_, true)) => {
                // User started editing or sketching: do not touch the active file on disk.
                app.warm_caches.jobs[i].include_active.store(false, Ordering::Relaxed);
            }
            Some((_, false)) => {}
        }

        match app.warm_caches.jobs[i].rx.try_recv() {
            Ok(cached_paths) => {
                let mut job = app.warm_caches.jobs.remove(i);
                if !cached_paths.is_empty() {
                    completed.push((std::mem::take(&mut job.pre_disks), cached_paths));
                }
            }
            Err(TryRecvError::Empty) => {
                i += 1;
            }
            Err(TryRecvError::Disconnected) => {
                app.warm_caches.jobs.remove(i);
            }
        }
    }

    for (pre_disks, cached_paths) in completed {
        let warmed: HashSet<PathBuf> = cached_paths.iter().map(|p| canonical_path(p)).collect();
        crate::documents::for_each_session_mut(app, |_, _, s| {
            if s.is_dirty() {
                return;
            }
            let Some(path) = s.path.as_deref() else { return };
            if !warmed.contains(&canonical_path(path)) {
                return;
            }
            if pre_disks.iter().any(|(uid, p, pre_disk)| *uid == s.uid && p == path && s.disk == *pre_disk) {
                s.disk = solidcraft_engine::io::design_lock::stamp(path);
            }
        });
    }

    if !app.warm_caches.jobs.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Run `component.warm_caches` off the window thread when explicitly requested by the user.
pub(crate) fn run_async(app: &mut SolveApp) {
    let mut request = crate::file_load::Request::new("", crate::file_load::Kind::WarmCaches);
    request.design.clone_from(&app.session.path);
    if app.docs.link_scope.is_some() {
        request.scope.clone_from(&app.docs.link_scope);
    }
    let _ = crate::file_load::begin_request(app, request);
}

/// Localized status summary after an explicitly requested `component.warm_caches` finishes.
pub(crate) fn completion_status(language: &str, result: &Result<Value, String>) -> String {
    let _language = solidcraft_ui_text::scope(language);
    match result {
        Ok(value) => {
            let cached = value["cached_count"].as_u64().unwrap_or(0);
            let errors = value["error_count"].as_u64().unwrap_or(0);
            if errors > 0 {
                let c = cached.to_string();
                let e = errors.to_string();
                tr!("warm_caches.done_warnings", cached = &c, errors = &e)
            } else if cached == 0 {
                tr!("warm_caches.done_none").to_string()
            } else {
                let c = cached.to_string();
                tr!("warm_caches.done", count = &c)
            }
        }
        Err(error) => crate::friendly_error("component.warm_caches", error),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use std::io::{Cursor, Read as _, Write as _};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use solidcraft_engine::Session;
    use solidcraft_io::{CacheStanding, DesignContainerReader};

    use crate::scenario::Harness;

    fn run(s: &mut Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }

    fn strip_all_caches(path: &Path) {
        let raw = std::fs::read(path).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(&raw)).unwrap();
        let mut out = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).unwrap();
                let name = entry.name().unwrap().to_string();
                if name.starts_with("cache/") {
                    continue;
                }
                let mut data = Vec::new();
                entry.read_to_end(&mut data).unwrap();
                writer.start_file(name, options).unwrap();
                writer.write_all(&data).unwrap();
            }
            writer.finish().unwrap();
        }
        std::fs::write(path, out.into_inner()).unwrap();
    }

    fn cache_standing_of(path: &Path) -> Option<CacheStanding> {
        let bytes = std::fs::read(path).unwrap();
        DesignContainerReader::new(Cursor::new(bytes)).unwrap().cache_standing()
    }

    fn build_two_level_uncached_assembly(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let part_a = dir.join("part_a.sc");
        let part_b = dir.join("part_b.sc");
        let top = dir.join("top.sc");

        for (p, h) in [(&part_a, 10), (&part_b, 20)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": h}));
            run(&mut s, "file.save", json!({"path": p, "cache": false}));
            strip_all_caches(p);
        }

        let mut top_s = Session::default();
        run(&mut top_s, "component.insert_design", json!({"path": &part_a, "name": "PartA"}));
        run(&mut top_s, "component.insert_design", json!({"path": &part_b, "name": "PartB", "translate": [20, 0, 0]}));
        run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
        strip_all_caches(&top);
        (part_a, part_b, top)
    }

    fn wait_for_background_warm(h: &mut Harness) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline && (!h.app.file_load.idle() || !h.app.warm_caches.idle()) {
            h.frames(1);
            std::thread::sleep(Duration::from_millis(10));
        }
        h.frames(2);
    }

    #[test]
    fn interactive_open_warms_silently_in_background_without_popup() {
        crate::i18n::install();
        let mut h = Harness::new();
        let (part_a, part_b, top) = build_two_level_uncached_assembly(&h.dir);

        let req = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h.app, req).unwrap();
        wait_for_background_warm(&mut h);

        // No popup or modal dialog is shown, and no toast/error status is emitted.
        assert!(h.app.dialog.is_none(), "silent warming must not open any dialog");
        assert!(
            h.app.status.as_ref().is_none_or(|(msg, _, is_err)| !*is_err && !msg.contains("Warmed")),
            "silent warming must not emit a toast or error status: {:?}",
            h.app.status
        );
        // Active session remains clean and its disk stamp stays in sync.
        assert!(!h.app.session.is_dirty(), "silent warming must not dirty the active session");
        assert!(!h.app.session.disk_changed(), "silent warming must refresh disk stamp cleanly");

        // Linked dependencies and the active assembly container caches are all warmed quietly.
        assert_eq!(cache_standing_of(&part_a), Some(CacheStanding::Current));
        assert_eq!(cache_standing_of(&part_b), Some(CacheStanding::Current));
        assert_eq!(cache_standing_of(&top), Some(CacheStanding::Current));
        assert_eq!(solidcraft_engine::inspect_linked_caches(&h.app.session).needs_cache, 0);
    }

    #[test]
    fn quiet_open_and_already_warm_assembly_skip_background_warming() {
        crate::i18n::install();
        let mut h = Harness::new();
        let (part_a, part_b, top) = build_two_level_uncached_assembly(&h.dir);

        // Quiet/control open must not trigger background warming or any dialog.
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut req = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        req.reply = Some(tx);
        crate::file_load::begin_request(&mut h.app, req).unwrap();
        wait_for_background_warm(&mut h);
        assert!(h.app.dialog.is_none());
        assert_eq!(cache_standing_of(&part_a), None, "quiet/control open must not warm caches");
        assert_eq!(cache_standing_of(&part_b), None, "quiet/control open must not warm caches");

        // Warm explicitly, then reopen interactively: completes cleanly with no popup and no dirty state.
        run(&mut h.app.session, "component.warm_caches", json!({}));
        let mut h2 = Harness::new();
        let req2 = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h2.app, req2).unwrap();
        wait_for_background_warm(&mut h2);
        assert!(h2.app.dialog.is_none());
        assert!(!h2.app.session.is_dirty());
        assert!(!h2.app.session.disk_changed());
        assert_eq!(solidcraft_engine::inspect_linked_caches(&h2.app.session).needs_cache, 0);
    }

    #[test]
    fn silent_warming_skips_readonly_and_missing_links_and_cancels_on_shutdown() {
        crate::i18n::install();
        let mut h = Harness::new();
        let writable = h.dir.join("writable.sc");
        let readonly = h.dir.join("readonly.sc");
        let missing = h.dir.join("missing.sc");
        let top = h.dir.join("top_safe.sc");

        for (p, height) in [(&writable, 10), (&readonly, 15), (&missing, 20)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": height}));
            run(&mut s, "file.save", json!({"path": p, "cache": false}));
            strip_all_caches(p);
        }

        let mut top_s = Session::default();
        run(&mut top_s, "component.insert_design", json!({"path": &writable, "name": "Writable"}));
        run(&mut top_s, "component.insert_design", json!({"path": &readonly, "name": "ReadOnly", "translate": [20, 0, 0]}));
        run(&mut top_s, "component.insert_design", json!({"path": &missing, "name": "Missing", "translate": [40, 0, 0]}));
        run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
        strip_all_caches(&top);

        let orig_perms = std::fs::metadata(&readonly).unwrap().permissions();
        let mut ro_perms = orig_perms.clone();
        ro_perms.set_readonly(true);
        std::fs::set_permissions(&readonly, ro_perms).unwrap();
        std::fs::remove_file(&missing).unwrap();

        let req = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h.app, req).unwrap();
        wait_for_background_warm(&mut h);

        // Restore original permissions so tempdir cleanup succeeds on all platforms.
        std::fs::set_permissions(&readonly, orig_perms).unwrap();

        assert!(h.app.dialog.is_none(), "read-only/missing links must not trigger a popup");
        assert!(!h.app.session.is_dirty());
        assert!(!h.app.session.disk_changed());
        assert_eq!(cache_standing_of(&writable), Some(CacheStanding::Current));
        assert_eq!(cache_standing_of(&readonly), None, "read-only linked file must stay untouched");

        // Shutdown cancellation cleanly clears all jobs.
        h.app.warm_caches.cancel_all();
        assert!(h.app.warm_caches.idle());
    }

    #[test]
    fn completion_status_reports_skipped_or_warnings_as_incomplete() {
        crate::i18n::install();
        let skipped = Ok(json!({
            "cached_count": 0,
            "error_count": 0,
            "skipped_count": 1,
            "warnings": [],
        }));
        let msg = super::completion_status("en", &skipped);
        assert!(
            msg.contains("could not be updated") && !msg.contains("already up to date"),
            "BUG-25481-STATUS: skipped warm must report incomplete status rather than all current: {msg}"
        );

        let warned = Ok(json!({
            "cached_count": 2,
            "error_count": 0,
            "skipped_count": 0,
            "warnings": ["stalled feature check"],
        }));
        let warned_msg = super::completion_status("en", &warned);
        assert!(
            warned_msg.contains("could not be updated"),
            "BUG-25481-WARNINGS-STATUS: non-empty warnings must report incomplete status: {warned_msg}"
        );
    }

    #[test]
    fn manual_warm_refreshes_background_and_dirty_tab_disk_stamps() {
        crate::i18n::install();
        let mut h = Harness::new();
        let (part_a, part_b, top) = build_two_level_uncached_assembly(&h.dir);

        // Open top quietly so silent warming does not run yet.
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut open_top = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        open_top.reply = Some(tx);
        crate::file_load::begin_request(&mut h.app, open_top).unwrap();
        wait_for_background_warm(&mut h);

        // Open part_a (clean) and part_b (dirtied after open) as additional tabs, switching to part_b before landing.
        let mut part_a_s = Session::default();
        run(&mut part_a_s, "doc.open", json!({"path": &part_a}));
        crate::documents::open_tab_behind(&mut h.app, part_a_s).unwrap();

        let mut part_b_s = Session::default();
        run(&mut part_b_s, "doc.open", json!({"path": &part_b}));
        run(&mut part_b_s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
        assert!(part_b_s.is_dirty());
        crate::documents::open_tab_behind(&mut h.app, part_b_s).unwrap();

        // Start manual WarmCaches on `top`, then switch active tab away to `part_b` before landing.
        super::run_async(&mut h.app);
        crate::documents::switch(&mut h.app, 1);
        wait_for_background_warm(&mut h);

        for open in crate::documents::open_sessions(&h.app) {
            assert!(!open.disk_changed(), "BUG-25481-STAMPS: open session {:?} reported stale disk_changed after manual WarmCaches", open.path);
        }
    }

    #[test]
    fn warming_never_hides_a_version_saved_by_someone_else() {
        crate::i18n::install();
        let mut h = Harness::new();
        let (part_a, _part_b, top) = build_two_level_uncached_assembly(&h.dir);
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": &part_a}));
        let uid = opened.uid;
        crate::documents::open_tab_behind(&mut h.app, opened).unwrap();

        // Someone else saves the part: the tab now shows an older version.
        let mut theirs = Session::default();
        run(&mut theirs, "doc.open", json!({"path": &part_a}));
        run(&mut theirs, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0]}));
        run(&mut theirs, "file.save", json!({"cache": false}));
        strip_all_caches(&part_a);

        let req = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h.app, req).unwrap();
        wait_for_background_warm(&mut h);
        assert_eq!(cache_standing_of(&part_a), Some(CacheStanding::Current));
        let tab = crate::documents::open_sessions(&h.app).into_iter().find(|s| s.uid == uid).unwrap();
        assert!(tab.disk_changed(), "BUG-25481-HIDDEN: the tab must still see that someone else saved its file");
    }
}
