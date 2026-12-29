//! Review moved assembly references without editing the source files. The table and native
//! pickers are bound to one document snapshot. Only the last, explicit Apply mutates it.

mod matches;
mod rows;
mod search;
mod view;

use crate::{SolveApp, ui_kit};
use rows::{List, Row};
use serde_json::{Value, json};
use solidcraft_engine::{Session, doc::Document};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Weak, mpsc},
    time::Duration,
};

const COMMAND: &str = "component.relocate";
type Check = Result<(), String>;

enum Reply {
    Listed(Vec<Row>),
    Found(search::Report),
    Checked(Vec<(usize, Check)>, search::Report),
    Applied(Box<Session>, Value, Vec<usize>),
}

type Job = mpsc::Receiver<Result<Reply, String>>;

#[derive(Default)]
pub(crate) struct Manager {
    uid: u64,
    base: Weak<Document>,
    revision: u64,
    path: Option<String>,
    list: List,
    choosing: Option<view::Chooser>,
    last_choice: Option<usize>,
    job: Option<Job>,
    applying: bool,
    recursive: bool,
    independent: bool,
    search_token: Option<Arc<()>>,
    notice: String,
    error: bool,
    area: Option<egui::Rect>,
    row_rects: Vec<(egui::Rect, usize)>,
    drops: Vec<(Vec<String>, Option<usize>)>,
}

fn worker(work: impl FnOnce() -> Result<Reply, String> + Send + 'static) -> Job {
    let (tx, rx) = mpsc::channel();
    let files = solidcraft_engine::io::vfs::ThreadContext::current();
    let run = move || {
        let _ = tx.send(files.run(work));
    };
    #[cfg(not(target_arch = "wasm32"))]
    let _ = std::thread::Builder::new().name("manage-links".into()).stack_size(16 * 1024 * 1024).spawn(run);
    #[cfg(target_arch = "wasm32")]
    run();
    rx
}

fn read_rows(mut copy: Session) -> Result<Reply, String> {
    let answer = copy.execute("component.links", &json!({})).map_err(|e| e.to_string())?;
    let rows = answer["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let component = entry["component"].as_u64()?;
            // List Links normalises a path for display. The stale-input guard needs the stored spelling.
            let path = copy.doc.links.get(&component)?.path.clone();
            let file = entry["file"].as_str().unwrap_or(&path).to_owned();
            let state = entry["state"].as_str().unwrap_or_else(|| match (entry["found"].as_bool(), entry["changed"].as_bool()) {
                (Some(false), _) => "missing",
                (Some(true), Some(true)) => "out_of_date",
                (Some(true), _) => "up_to_date",
                _ => "unknown",
            });
            Some(Row {
                component,
                name: entry["name"].as_str().unwrap_or_default().into(),
                path,
                file,
                state: state.into(),
                reason: entry["reason"].as_str().unwrap_or_default().into(),
                ..Default::default()
            })
        })
        .collect();
    Ok(Reply::Listed(rows))
}

pub(super) fn open(app: &mut SolveApp) {
    if app.file_picker_busy() || app.file_load_holds() {
        return;
    }
    if app.link_manager.as_ref().is_some_and(|m| m.current(&app.session)) {
        return;
    }
    let mut m = Box::new(Manager { list: List::new(Vec::new()), ..Default::default() });
    m.reload(&app.session);
    app.link_manager = Some(m);
}

impl Manager {
    fn current(&self, s: &Session) -> bool {
        self.uid == s.uid && self.revision == s.revision && self.path == s.path && self.base.ptr_eq(&Arc::downgrade(&s.doc))
    }

    fn reload(&mut self, s: &Session) {
        self.uid = s.uid;
        self.base = Arc::downgrade(&s.doc);
        self.revision = s.revision;
        self.path = s.path.clone();
        self.row_rects.clear();
        self.choosing = None;
        self.last_choice = None;
        self.search_token = None;
        self.applying = false;
        let copy = s.scratch_for_links();
        self.job = Some(worker(move || read_rows(copy)));
    }

    fn update_rows(&mut self, mut rows: Vec<Row>) {
        let old: HashMap<_, _> = self.list.rows.iter().map(|r| (r.component, r)).collect();
        for row in &mut rows {
            if let Some(before) = old.get(&row.component)
                && before.path == row.path
                && before.file == row.file
            {
                row.hidden = before.hidden;
                row.target.clone_from(&before.target);
                row.selected = before.selected;
                row.check.clone_from(&before.check);
            }
        }
        self.list.rows = rows;
        self.list.invalidate();
        self.list.refresh();
        if !self.list.extension.is_empty() && !self.list.extensions().contains(&self.list.extension) {
            self.list.extension.clear();
            self.list.refresh();
        }
    }

    fn message(&mut self, notice: String, error: bool) {
        self.notice = notice;
        self.error = error;
    }

    fn receive_matches(&mut self, result: search::Report) {
        for (i, file) in result.pairs {
            let row = &mut self.list.rows[i];
            row.target = Some(file);
            row.check = Some(Ok(()));
        }
        for i in result.missing {
            self.list.rows[i].matches = Some(rows::Copies::new(Vec::new()));
        }
        for (i, paths) in result.ambiguous {
            self.list.rows[i].matches = Some(rows::Copies::new(paths));
        }
        self.list.invalidate();
        self.list.refresh();
    }

    fn poll(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let answer = match job.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(60));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(tr!("link_manager.failed").to_string()),
            Ok(r) => r,
        };
        self.job = None;
        self.search_token = None;
        self.applying = false;
        if !self.current(&app.session) {
            return;
        }
        match answer {
            Err(msg) => self.message(msg, true),
            Ok(Reply::Listed(rows)) => self.update_rows(rows),
            Ok(Reply::Found(result)) => {
                self.message(
                    tr!(
                        "link_manager.found",
                        found = &result.pairs.len().to_string(),
                        missing = &result.missing.len().to_string(),
                        ambiguous = &result.ambiguous.len().to_string(),
                        skipped = &result.skipped.to_string()
                    ),
                    !result.missing.is_empty() || !result.ambiguous.is_empty() || result.skipped != 0,
                );
                self.receive_matches(result);
            }
            Ok(Reply::Checked(results, found)) => {
                let first = results.iter().find_map(|(i, r)| r.as_ref().err().map(|e| format!("{} — {e}", self.list.rows[*i].name)));
                for (i, result) in results {
                    self.list.rows[i].check = Some(result);
                }
                self.receive_matches(found);
                if let Some(error) = first {
                    self.message(error, true);
                }
            }
            Ok(Reply::Applied(copy, reply, ids)) => {
                if app.file_load_holds() || app.file_picker_busy() {
                    self.message(tr!("link_manager.stale").into(), true);
                    return;
                }
                // Relocation changes paths only. Keep any selection made while checking files.
                let mut copy = copy;
                copy.selection.clone_from(&app.session.selection);
                copy.selection_all_bodies = app.session.selection_all_bodies;
                if let Err(e) = app.session.accept_computed(*copy) {
                    self.message(e.to_string(), true);
                    return;
                }
                for &i in &ids {
                    self.list.rows[i].reset_proposal();
                    self.list.rows[i].selected = false;
                }
                self.list.invalidate();
                let warnings = reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
                app.big_operation = true;
                app.finish_command(COMMAND, &Ok(reply));
                crate::open_meshing::resume_if_cold(app, true);
                let mut text = tr!("link_manager.applied", count = &ids.len().to_string());
                if !warnings.is_empty() {
                    text.push('\n');
                    text.push_str(&warnings);
                }
                app.set_status(text.clone(), !warnings.is_empty());
                self.message(text, !warnings.is_empty());
                self.reload(&app.session);
            }
        }
    }

    fn folder(&mut self, s: &Session, indices: &[usize], folder: &str) {
        if indices.is_empty() || !self.current(s) || self.job.is_some() {
            return;
        }
        self.last_choice = None;
        let mut wanted = Vec::new();
        let mut proposals = Vec::with_capacity(indices.len());
        for &i in indices {
            let row = &self.list.rows[i];
            let Some(leaf) = matches::leaf(if row.file.is_empty() { &row.path } else { &row.file }) else {
                self.message(tr!("link_manager.invalid").into(), true);
                return;
            };
            if self.recursive {
                wanted.push(search::Wanted { index: i, component: row.component, old: row.path.clone(), name: leaf.to_owned() });
            } else {
                proposals.push((i, Path::new(folder).join(leaf).to_string_lossy().into_owned()));
            }
        }
        if self.recursive {
            for &i in indices {
                self.list.rows[i].reset_proposal();
            }
            self.list.invalidate();
            self.list.refresh();
            let copy = s.scratch_for_links();
            let root = folder.to_owned();
            let token = Arc::new(());
            let alive = Arc::downgrade(&token);
            self.search_token = Some(token);
            self.job = Some(worker(move || Ok(Reply::Found(search::find(&copy, &root, wanted, alive)))));
            return;
        }
        self.message(tr!("link_manager.staged", count = &indices.len().to_string()), false);
        self.stage(s, proposals);
    }

    fn dropped(&mut self, s: &Session, paths: &[String], over: Option<usize>) {
        let p = matches::match_drop(&self.list, paths, over);
        self.message(
            tr!(
                "link_manager.matched",
                assigned = &p.pairs.len().to_string(),
                ambiguous = &p.ambiguous.to_string(),
                unmatched = &p.unmatched.to_string()
            ),
            p.unmatched + p.ambiguous > 0,
        );
        self.stage_batch(s, p.pairs, p.choices);
    }

    fn stage(&mut self, s: &Session, pairs: Vec<(usize, String)>) {
        self.stage_batch(s, pairs, Vec::new());
    }

    fn stage_batch(&mut self, s: &Session, pairs: Vec<(usize, String)>, choices: Vec<matches::Alternatives>) {
        if (pairs.is_empty() && choices.is_empty()) || !self.current(s) || self.job.is_some() {
            return;
        }
        self.last_choice = None;
        let mut alternatives = Vec::with_capacity(choices.len());
        for (i, paths) in choices {
            let row = &mut self.list.rows[i];
            row.reset_proposal();
            row.selected = true;
            alternatives.push((i, row.component, row.path.clone(), paths));
        }
        let mut batch = Vec::with_capacity(pairs.len());
        for (i, target) in pairs {
            let row = &mut self.list.rows[i];
            row.reset_proposal();
            row.target = Some(target.clone());
            row.selected = true;
            batch.push((i, row.component, row.path.clone(), target));
        }
        self.list.invalidate();
        self.list.refresh();
        let copy = s.scratch_for_links();
        self.job = Some(worker(move || {
            let checks = batch
                .into_iter()
                .map(|(i, id, old, new)| {
                    let result = copy.check_link_relocation(id, &old, &new).map_err(|e| e.to_string());
                    (i, result)
                })
                .collect();
            let mut found = search::Report::default();
            for (i, id, old, paths) in alternatives {
                let verified = paths.iter().filter(|p| copy.check_link_relocation(id, &old, p).is_ok()).cloned().collect();
                found.record(i, verified);
            }
            Ok(Reply::Checked(checks, found))
        }));
    }

    fn choose(&mut self, s: &Session) {
        let Some(view::Chooser { row: i, selected: Some(n) }) = self.choosing.take() else { return };
        if !self.current(s) || self.job.is_some() || !self.list.visible().contains(&i) {
            return;
        }
        let Some(path) = self.list.rows[i].matches.as_ref().and_then(|copies| copies.paths.get(n)).cloned() else { return };
        // The file may have been moved or replaced since the scan. Recheck it, but
        // keep every choice available so the user can change their mind before Apply.
        let choices = self.list.rows[i].matches.take();
        self.notice.clear();
        self.stage(s, vec![(i, path.to_string())]);
        self.list.rows[i].matches = choices;
        self.last_choice = Some(i);
    }

    fn discard(&mut self) {
        for i in self.list.selected() {
            self.list.rows[i].reset_proposal();
        }
        self.list.invalidate();
        self.list.refresh();
        self.notice.clear();
    }

    fn apply(&mut self, s: &Session) {
        if self.job.is_some() || !self.current(s) {
            return;
        }
        let ids = self.list.selected();
        if ids.is_empty() {
            return;
        }
        let mut links = Vec::with_capacity(ids.len());
        let mut seen = HashMap::new();
        for &i in &ids {
            let row = &self.list.rows[i];
            let Some(path) = &row.target else {
                self.message(tr!("link_manager.reject").to_string(), true);
                return;
            };
            if !matches!(row.check, Some(Ok(()))) {
                let note = row.check.as_ref().and_then(|c| c.as_ref().err()).cloned().unwrap_or_else(|| tr!("link_manager.reject").into());
                self.message(note, true);
                return;
            }
            let key = |p: &str| if cfg!(windows) { p.replace('\\', "/").to_lowercase() } else { p.to_owned() };
            let source = key(&row.file);
            if let Some(previous) = seen.insert(key(path), source.clone())
                && previous != source
            {
                self.message(tr!("link_manager.duplicate").into(), true);
                return;
            }
            links.push(json!({"component":row.component,"previous_path":row.path,"path":path}));
        }
        let mut copy = s.scratch();
        self.applying = true;
        self.job = Some(worker(move || {
            let reply = copy.execute(COMMAND, &json!({"links":links})).map_err(|e| e.to_string())?;
            Ok(Reply::Applied(Box::new(copy), reply, ids))
        }));
    }
}

/// Take the event before the normal document opener. The native backend reports the last
/// pointer position, not a separate point on the drop event.
pub(super) fn take_drops(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(m) = app.link_manager.as_mut() else { return };
    if m.independent || m.uid != app.session.uid {
        return;
    }
    enqueue(m, &app.session, ctx);
}

fn enqueue(m: &mut Manager, session: &Session, ctx: &egui::Context) {
    if ctx.input(|i| i.raw.dropped_files.is_empty()) {
        return;
    }
    let pos = ctx.input(|i| i.pointer.latest_pos());
    if !m.independent
        && let Some(at) = pos
        && !m.area.is_some_and(|rect| rect.contains(at))
    {
        return;
    }
    let files = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
    if m.applying || m.choosing.is_some() || !m.current(session) {
        return;
    }
    let paths: Vec<_> = files.iter().filter_map(|f| f.path().to_str()).filter(|p| !p.is_empty()).map(str::to_owned).collect();
    if paths.is_empty() {
        m.message(tr!("link_manager.no_path").into(), true);
        return;
    }
    let over = pos.and_then(|p| m.row_rects.iter().find(|(rect, _)| rect.contains(p)).map(|x| x.1));
    m.drops.push((paths, over));
}

fn pick(app: &mut SolveApp, one: Option<usize>) {
    let Some(m) = app.link_manager.as_ref() else {
        return;
    };
    let ids = m.list.selected();
    let base = m.base.clone();
    let answer = move |app: &mut SolveApp, answer: Option<String>| {
        let (Some(m), Some(path)) = (app.link_manager.as_mut(), answer) else { return };
        if !base.ptr_eq(&m.base) || !m.current(&app.session) || m.job.is_some() {
            return;
        }
        if let Some(i) = one {
            if m.list.visible().contains(&i) {
                m.message(tr!("link_manager.staged", count = "1"), false);
                m.stage(&app.session, vec![(i, path)]);
            }
        } else if m.list.selected() == ids {
            m.folder(&app.session, &ids, &path);
        }
    };
    if one.is_some() { app.pick_open(answer) } else { app.pick_folder("", answer) }
}

pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut m) = app.link_manager.take() else { return };
    if m.uid != app.session.uid {
        return;
    }
    m.poll(app, ctx);
    let stale = !m.current(&app.session);
    let blocked = app.file_picker_busy() || app.file_load_holds();
    if !stale && !blocked && m.job.is_none() && m.choosing.is_none() && !m.drops.is_empty() {
        let (paths, over) = m.drops.remove(0);
        m.dropped(&app.session, &paths, over);
    }
    let mut action = None;
    m.independent = !cfg!(target_arch = "wasm32") && !ctx.embed_viewports();
    if m.independent {
        let title = match m.path.as_deref().and_then(matches::leaf) {
            Some(name) => format!("{} — {name}", tr!("link_manager.title")),
            None => tr!("link_manager.title").to_string(),
        };
        let builder = crate::window_chrome::popout_viewport(egui::ViewportBuilder::default(), ctx.viewport_id())
            .with_title(title)
            .with_resizable(true)
            .with_min_inner_size([490., 340.])
            .with_inner_size([1080., 580.]);
        let mut close = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("sc_manage_links", m.uid)), builder, |ui, _| {
            close = ui.input(|i| i.viewport().close_requested());
            if !close {
                enqueue(&mut m, &app.session, ui.ctx());
                action = m.window_body(ui, stale, blocked);
            }
        });
        if close {
            return;
        }
    } else {
        let width = (ctx.content_rect().width() - 32.).clamp(260., 1140.);
        let (closed, pressed) = ui_kit::Window::new(egui::Id::unique("sc_manage_links"), "link", tr!("link_manager.title"))
            .cards(width / solidcraft_theme::Tokens::get().form_card_width)
            .fields()
            .actions("", tr!("ui.close"), None)
            .show(ctx, true, |ui| {
                action = m.contents(ui, stale, blocked);
                m.area = Some(ui.min_rect().intersect(ui.clip_rect()));
            });
        if closed || pressed == ui_kit::Action::Cancel {
            return;
        }
    }
    let mut picker = None;
    if !blocked && m.job.is_none() {
        match action {
            Some(view::Action::Refresh) => {
                if stale {
                    m.list = List::new(Vec::new());
                    m.drops.clear();
                }
                m.notice.clear();
                m.reload(&app.session);
            }
            Some(view::Action::Choose) if !stale => m.choose(&app.session),
            Some(view::Action::Apply) if !stale => m.apply(&app.session),
            Some(view::Action::Pick(i)) if !stale => picker = Some(i),
            _ => {}
        }
    }
    if m.job.is_some() || (m.choosing.is_none() && !m.drops.is_empty()) {
        ctx.request_repaint_after(Duration::from_millis(40));
    }
    app.link_manager = Some(m);
    if let Some(one) = picker {
        pick(app, one);
    }
}

#[cfg(test)]
mod tests;
