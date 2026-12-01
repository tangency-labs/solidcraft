//! Post-open linked cache inspection and confirmation prompt (`warm_caches_prompt`).
//!
//! Opening an assembly never blocks on warming its linked `.sc` dependencies. Instead, once an
//! interactive `.sc` open completes and its session is active, a lightweight background thread
//! inspects linked `.sc` metadata/headers only (without evaluating B-rep geometry). If any
//! cache-eligible dependencies lack an up-to-date cache for this build, a confirmation dialog
//! asks whether to run `component.warm_caches` in the background.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::Value;
use solidcraft_engine::doc::DesignLink;
use solidcraft_engine::io::vfs::PathScope;
use solidcraft_engine::{LinkedCacheSummary, inspect_linked_caches_from_links};

use crate::SolveApp;
use crate::ui_kit;

/// A pending confirmation asking whether to warm linked `.sc` caches for an open design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarmCachesPrompt {
    /// The design it is about ([`solidcraft_engine::Session::uid`]).
    pub session: u64,
    /// Number of reachable writable `.sc` dependencies that lack a current cache.
    pub needs_cache: usize,
    /// Total distinct reachable `.sc` dependencies discovered across the link DAG.
    pub total_linked: usize,
}

/// An in-flight metadata-only inspection running on a background thread.
pub(crate) struct PendingInspection {
    pub(crate) session: u64,
    rx: Receiver<LinkedCacheSummary>,
}

/// The user's answer to the cache-warming confirmation prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Warm,
    NotNow,
}

/// Queue a metadata-only linked-cache inspection for the active session when opened interactively.
pub(crate) fn start_inspection(app: &mut SolveApp, scope: Option<PathScope>) {
    if app.docs.quiet_open || app.session.doc.links.is_empty() {
        return;
    }
    if !app.session.path.as_deref().is_some_and(solidcraft_engine::io::is_design_path) {
        return;
    }
    let session = app.session.uid;
    let design_path = app.session.path.clone();
    let links = app.session.doc.links.clone();
    start_inspection_for(app, session, design_path, links, scope);
}

/// Queue a metadata-only linked-cache inspection for a specific open `session` uid.
pub(crate) fn start_inspection_for(
    app: &mut SolveApp,
    session: u64,
    design_path: Option<String>,
    links: BTreeMap<u64, DesignLink>,
    scope: Option<PathScope>,
) {
    if app.docs.quiet_open || links.is_empty() {
        return;
    }
    if !design_path.as_deref().is_some_and(solidcraft_engine::io::is_design_path) {
        return;
    }
    if app.warm_caches_dismissed.contains(&session)
        || app.warm_caches_prompt.iter().any(|p| p.session == session)
        || app.warm_caches_inspect.iter().any(|p| p.session == session)
    {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let scope = scope.or_else(|| app.docs.link_scope.clone()).or_else(solidcraft_engine::io::vfs::current_scope);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let spawned = std::thread::Builder::new().name("warm-caches-inspect".into()).spawn(move || {
            let summary = solidcraft_engine::io::vfs::scoped(scope, || inspect_linked_caches_from_links(design_path.as_deref(), &links));
            let _ = tx.send(summary);
        });
        if spawned.is_ok() {
            app.warm_caches_inspect.push(PendingInspection { session, rx });
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let summary = solidcraft_engine::io::vfs::scoped(scope, || inspect_linked_caches_from_links(design_path.as_deref(), &links));
        let _ = tx.send(summary);
        app.warm_caches_inspect.push(PendingInspection { session, rx });
    }
}

/// Enqueue a prompt for `session` if any reachable dependencies need caching and it is still open.
pub(crate) fn enqueue_if_needed(app: &mut SolveApp, session: u64, summary: LinkedCacheSummary) {
    if summary.needs_cache == 0 || app.warm_caches_dismissed.contains(&session) {
        return;
    }
    let is_open = crate::documents::open_sessions(app).iter().any(|s| s.uid == session);
    if !is_open {
        return;
    }
    if let Some(existing) = app.warm_caches_prompt.iter_mut().find(|p| p.session == session) {
        existing.needs_cache = summary.needs_cache;
        existing.total_linked = summary.total_linked;
    } else {
        app.warm_caches_prompt.push(WarmCachesPrompt { session, needs_cache: summary.needs_cache, total_linked: summary.total_linked });
    }
}

/// Poll finished background inspections and prune prompts for closed sessions.
pub fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    let open: Vec<u64> = crate::documents::open_sessions(app).iter().map(|s| s.uid).collect();
    app.warm_caches_prompt.retain(|p| open.contains(&p.session));
    app.warm_caches_dismissed.retain(|s| open.contains(s));
    app.warm_caches_inspect.retain(|job| open.contains(&job.session));

    let mut completed = Vec::new();
    let mut i = 0;
    while i < app.warm_caches_inspect.len() {
        match app.warm_caches_inspect[i].rx.try_recv() {
            Ok(summary) => {
                let job = app.warm_caches_inspect.remove(i);
                completed.push((job.session, summary));
            }
            Err(TryRecvError::Empty) => {
                i += 1;
            }
            Err(TryRecvError::Disconnected) => {
                app.warm_caches_inspect.remove(i);
            }
        }
    }
    for (session, summary) in completed {
        enqueue_if_needed(app, session, summary);
    }
    if !app.warm_caches_inspect.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}

fn prompt_detail(needs: usize, total: usize) -> String {
    let total_str = total.to_string();
    if needs >= total {
        if total == 1 { tr!("warm_caches.prompt_all_one").to_string() } else { tr!("warm_caches.prompt_all_many", total = &total_str) }
    } else if needs == 1 {
        tr!("warm_caches.prompt_part_one", total = &total_str)
    } else {
        let needs_str = needs.to_string();
        tr!("warm_caches.prompt_part_many", needs = &needs_str, total = &total_str)
    }
}

/// Draw the cache-warming confirmation dialog when one is queued for the active design.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    poll(app, ctx);
    let session = app.session.uid;
    if app.link_folders_prompt.iter().any(|p| p.session == session) || app.network_prompt.is_some() || !app.lock_prompts.is_empty() || app.disk_prompt
    {
        return;
    }
    let Some(prompt) = app.warm_caches_prompt.iter().find(|p| p.session == session).cloned() else {
        return;
    };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let detail = prompt_detail(prompt.needs_cache, prompt.total_linked);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_warm_caches_prompt"), "help", tr!("warm_caches.prompt_title"))
        .actions(tr!("warm_caches.prompt_warm"), tr!("warm_caches.prompt_not_now"), None)
        .selected(ui_kit::Action::Cancel)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &detail, ui_kit::Text::Report("warm_caches_prompt", false));
        });
    let mut chosen = match action {
        ui_kit::Action::Ok => Some(Answer::Warm),
        ui_kit::Action::Cancel => Some(Answer::NotNow),
        _ if closed => Some(Answer::NotNow),
        _ => None,
    };
    if ctx.input(|x| x.key_pressed(egui::Key::Escape)) {
        chosen = Some(Answer::NotNow);
        app.esc_handled = true;
    }
    if let Some(a) = chosen {
        answer(app, a);
    }
}

/// Act on the user's answer for the active design's cache-warming confirmation prompt.
pub fn answer(app: &mut SolveApp, answer: Answer) {
    let shown = app.session.uid;
    let Some(at) = app.warm_caches_prompt.iter().position(|p| p.session == shown) else {
        return;
    };
    let WarmCachesPrompt { session, .. } = app.warm_caches_prompt.remove(at);
    if !app.warm_caches_dismissed.contains(&session) {
        app.warm_caches_dismissed.push(session);
    }
    if answer == Answer::Warm {
        run_async(app);
    }
}

/// Run `component.warm_caches` off the window thread with progress and cancellation support.
pub(crate) fn run_async(app: &mut SolveApp) {
    let mut request = crate::file_load::Request::new("", crate::file_load::Kind::WarmCaches);
    request.design.clone_from(&app.session.path);
    if app.docs.link_scope.is_some() {
        request.scope.clone_from(&app.docs.link_scope);
    }
    let _ = crate::file_load::begin_request(app, request);
}

/// Localized status summary after background `component.warm_caches` finishes.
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

    use super::*;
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

    fn wait_for_prompt_poll(h: &mut Harness) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && (!h.app.warm_caches_inspect.is_empty() || !h.app.file_load.idle()) {
            h.frames(1);
            std::thread::sleep(Duration::from_millis(10));
        }
        h.frames(2);
    }

    #[test]
    fn interactive_open_prompts_with_exact_counts_without_auto_warming() {
        crate::i18n::install();
        let mut h = Harness::new();
        let (part_a, part_b, top) = build_two_level_uncached_assembly(&h.dir);

        let req = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h.app, req).unwrap();
        wait_for_prompt_poll(&mut h);

        // Opening alone must NOT warm linked caches automatically.
        assert_eq!(cache_standing_of(&part_a), None);
        assert_eq!(cache_standing_of(&part_b), None);

        let prompt = h.app.warm_caches_prompt.iter().find(|p| p.session == h.app.session.uid).expect("expected warm caches prompt");
        assert_eq!(prompt.needs_cache, 2);
        assert_eq!(prompt.total_linked, 2);
    }

    #[test]
    fn quiet_open_and_current_caches_do_not_prompt() {
        crate::i18n::install();
        let mut h = Harness::new();
        let (_part_a, _part_b, top) = build_two_level_uncached_assembly(&h.dir);

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut req = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        req.reply = Some(tx);
        crate::file_load::begin_request(&mut h.app, req).unwrap();
        wait_for_prompt_poll(&mut h);
        assert!(h.app.warm_caches_prompt.is_empty(), "quiet/control open must not enqueue prompt");

        // Warm all dependencies explicitly, then open interactively: must not prompt when needs_cache == 0.
        run(&mut h.app.session, "component.warm_caches", json!({}));
        let mut h2 = Harness::new();
        let req2 = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h2.app, req2).unwrap();
        wait_for_prompt_poll(&mut h2);
        assert!(h2.app.warm_caches_prompt.is_empty(), "already-warm assembly must not prompt");
    }

    #[test]
    fn not_now_dismisses_and_warm_runs_background_warming() {
        crate::i18n::install();
        let mut h = Harness::new();
        let (part_a, part_b, top) = build_two_level_uncached_assembly(&h.dir);

        let req = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h.app, req).unwrap();
        wait_for_prompt_poll(&mut h);
        let session_uid = h.app.session.uid;
        assert_eq!(h.app.warm_caches_prompt.len(), 1);

        // Answering NotNow dismisses this session and prevents re-asking.
        answer(&mut h.app, Answer::NotNow);
        assert!(h.app.warm_caches_prompt.is_empty());
        assert!(h.app.warm_caches_dismissed.contains(&session_uid));
        start_inspection(&mut h.app, None);
        wait_for_prompt_poll(&mut h);
        assert!(h.app.warm_caches_prompt.is_empty());
        assert_eq!(cache_standing_of(&part_a), None);

        // Fresh interactive open where the user confirms Warm: warms linked + active files in background.
        let mut h2 = Harness::new();
        let req2 = crate::file_load::Request::new(&top.to_string_lossy(), crate::file_load::Kind::Open);
        crate::file_load::begin_request(&mut h2.app, req2).unwrap();
        wait_for_prompt_poll(&mut h2);
        assert_eq!(h2.app.warm_caches_prompt.len(), 1);

        answer(&mut h2.app, Answer::Warm);
        wait_for_prompt_poll(&mut h2);
        assert!(h2.app.warm_caches_prompt.is_empty());
        assert_eq!(cache_standing_of(&part_a), Some(CacheStanding::Current));
        assert_eq!(cache_standing_of(&part_b), Some(CacheStanding::Current));
        assert_eq!(solidcraft_engine::inspect_linked_caches(&h2.app.session).needs_cache, 0);
    }
}
