//! Source files and native per-document TSX editors.
use crate::tsx_source::{Change, History, Revision, run_reader};
use crate::{SolveApp, file_load, ui_kit};
use solidcraft_engine::io::safe_write::create_atomic;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    pub files: bool,
    search: crate::solid_code::Search,
    documents: std::collections::HashMap<u64, crate::solid_code::Editor>,
    path: String,
    draft: String,
    editor: u64,
    history: History,
    recovery: crate::tsx_source::Recovery,
    worker: Option<(Change, Receiver<Reply>)>,
    error: Option<String>,
}

type Reply = io::Result<Revision>;

/// Build a snapshot in its own new directory. Native History is literal data.
/// Never send it to an executable or grant it sibling files as implicit assets.
pub(crate) fn build(file: Revision, reader: Option<&Path>) -> io::Result<Revision> {
    build_with_assets(file, reader, &[])
}

pub(crate) fn build_with_assets(file: Revision, reader: Option<&Path>, assets: &[String]) -> io::Result<Revision> {
    let selected = file
        .parts
        .selected(assets)
        .filter(|map| map.len() == file.parts.count())
        .ok_or_else(|| io::Error::other("Select each required linked part exactly once"))?;
    if solidcraft_engine::solid_code::is_history(&file.text) {
        let source = file.text.clone();
        let parts = file.parts.clone();
        return file.build(create_atomic, |_, output| build_history(&source, output, &parts, &selected));
    }
    let reader = reader.ok_or_else(|| io::Error::other("Set SOLIDCRAFT_TSX_RUNTIME to the trusted static reader"))?;
    file.build(create_atomic, |input, output| run_reader(reader, input, output))
}

fn build_history(
    source: &str,
    output: &Path,
    parts: &crate::tsx_source::Parts,
    assets: &std::collections::BTreeMap<String, String>,
) -> io::Result<PathBuf> {
    use solidcraft_engine::{Session, solid_code};
    let mut session = Session::default();
    session.execute("code.apply", &serde_json::json!({"source":source, "assets":assets})).map_err(io::Error::other)?;
    let linked = output.with_file_name("linked.sc");
    // Let the normal container writer rebase the approved links for this copy.
    session.path = Some(linked.to_str().ok_or_else(|| io::Error::other("Invalid design path"))?.to_owned());
    let text = solid_code::verified(&session.doc).map_err(io::Error::other)?;
    let bytes = session.design_container(solidcraft_engine::io::DesignCompression::Fast, false, true).map_err(io::Error::other)?;
    let reopened = solidcraft_engine::io::read_design(&bytes).map_err(io::Error::other)?;
    if solid_code::verified(&reopened).map_err(io::Error::other)? != text {
        return Err(io::Error::other("The saved design did not retain the verified History source"));
    }
    parts.verify(assets)?;
    create_atomic(&linked, &bytes)?;
    Ok(linked)
}

pub fn configured() -> Option<Panel> {
    Some(Panel { visible: std::env::var_os("SOLIDCRAFT_TSX_SHOW").is_some(), ..Default::default() })
}

impl Panel {
    pub(crate) fn pending(&self, uid: u64) -> bool {
        self.documents.get(&uid).is_some_and(|editor| editor.dirty())
    }

    pub(crate) fn pending_file(&self) -> bool {
        self.history.current.as_ref().is_some_and(|file| self.draft != file.text)
    }

    fn request_build(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        let count = self.history.current.as_ref().map_or(0, |file| file.parts.count());
        if count == 0 {
            self.start(Change::Build, ctx, Vec::new());
            return;
        }
        self.error = None;
        let uid = app.session.uid;
        Self::choose_parts(app, ctx.clone(), self.editor, uid, count, Vec::new());
    }

    fn choose_parts(app: &mut SolveApp, ctx: egui::Context, editor: u64, uid: u64, remaining: usize, mut selected: Vec<String>) {
        let label = tr!(app, "tsx.linked_parts", count = &remaining.to_string());
        app.pick_files(&label, &["sc", "scprt"], move |app, paths| {
            if paths.is_empty() || app.session.uid != uid {
                return;
            }
            let Some(panel) = app.tsx.as_mut() else { return };
            if panel.editor != editor || !panel.visible || !panel.files || panel.worker.is_some() || panel.pending_file() {
                return;
            }
            let Some(file) = &panel.history.current else { return };
            selected.extend(paths);
            let Some(grants) = file.parts.selected(&selected) else {
                panel.error = Some(tr!("tsx.invalid_parts").to_owned());
                return;
            };
            let missing = file.parts.count().saturating_sub(grants.len());
            if missing == 0 {
                panel.start(Change::Build, &ctx, selected);
            } else {
                // A native picker can select only one directory at a time.
                Self::choose_parts(app, ctx, editor, uid, missing, selected);
            }
        });
    }

    fn start(&mut self, change: Change, ctx: &egui::Context, assets: Vec<String>) {
        let source = match change {
            Change::Back => self.history.past.last(),
            Change::Forward => self.history.future.last(),
            _ => self.history.current.as_ref(),
        }
        .cloned();
        let path = PathBuf::from(&self.path);
        let text = self.draft.clone();
        let ctx = ctx.clone();
        let (send, receive) = channel();
        self.error = None;
        let job = move || {
            if matches!(change, Change::Open) {
                return Revision::open(path);
            }
            let file = source.ok_or_else(|| io::Error::other("Missing revision"))?;
            match change {
                Change::Save => file.save_as(path, text, create_atomic),
                Change::Build => build_with_assets(file, std::env::var_os("SOLIDCRAFT_TSX_RUNTIME").map(PathBuf::from).as_deref(), &assets),
                _ => {
                    file.verify()?;
                    Ok(file)
                }
            }
        };
        match std::thread::Builder::new().name("tsx-source".into()).stack_size(16 << 20).spawn(move || {
            let _ = send.send(job());
            ctx.request_repaint();
        }) {
            Ok(_) => self.worker = Some((change, receive)),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn poll(&mut self, app: &mut SolveApp) {
        let Some((change, receive)) = self.worker.take() else { return };
        let revision = match receive.try_recv() {
            Err(TryRecvError::Empty) => {
                self.worker = Some((change, receive));
                return;
            }
            Err(TryRecvError::Disconnected) => {
                self.error = Some(tr!("tsx.stopped").to_owned());
                return;
            }
            Ok(Err(error)) => {
                self.error = Some(error.to_string());
                return;
            }
            Ok(Ok(revision)) => revision,
        };
        if let Some(design) = revision.design() {
            let Some(path) = design.to_str() else {
                self.error = Some(tr!("tsx.invalid_path").to_owned());
                return;
            };
            let mut request = file_load::Request::new(path, file_load::Kind::Open);
            request.new_tab = true;
            let linked = design.file_name().is_some_and(|n| n == "linked.sc");
            request.options.insert("read_only".into(), (!linked).into());
            self.files = !linked;
            if let Err(error) = file_load::begin_request(app, request) {
                self.error = Some(error);
                return;
            }
        }
        self.path = revision.path.to_string_lossy().into_owned();
        self.draft.clone_from(&revision.text);
        self.editor = self.editor.wrapping_add(1);
        self.history.accept(change, revision);
    }

    fn body(&mut self, app: &mut SolveApp, ui: &mut egui::Ui) {
        if solidcraft_engine::solid_code::source(&app.session.doc).is_some() || self.pending(app.session.uid) {
            if !self.files {
                let editor = self.documents.entry(app.session.uid).or_default();
                self.files = editor.body(app, ui);
                return;
            }
            if ui_kit::text_button(ui, tr!("tsx.current"), true).clicked() {
                self.files = false;
            }
        }
        let current = self.history.current.as_ref();
        let busy = self.worker.is_some();
        let mut action = None;
        ui.add_enabled_ui(!busy, |ui| {
            ui_kit::text(ui, tr!("tsx.path"), ui_kit::Text::Cell);
            ui_kit::field(ui, &mut self.path);
            if let Some(file) = current {
                ui_kit::text(ui, &file.path.to_string_lossy(), ui_kit::Text::Cell);
            }
            let dirty = current.is_some_and(|file| self.draft != file.text);
            if dirty && let Err(e) = self.recovery.record(&self.draft) {
                self.error = Some(e.to_string());
            }
            let built = current.and_then(Revision::design);
            let status = if matches!(self.worker, Some((Change::Build, _))) {
                tr!("tsx.building")
            } else if busy {
                tr!("tsx.busy")
            } else if dirty {
                tr!("tsx.draft")
            } else if self.error.is_some() {
                tr!("tsx.unverified")
            } else if let Some(design) = built {
                if app.session.path.as_deref().map(Path::new) != Some(design) {
                    tr!("tsx.other_tab")
                } else if app.session.is_dirty() || !app.session.read_only {
                    tr!("tsx.diverged")
                } else {
                    tr!("tsx.checked")
                }
            } else {
                tr!("tsx.unbuilt")
            };
            ui_kit::text(ui, status, ui_kit::Text::Cell);
            if dirty && let Some(path) = &self.recovery.path {
                ui_kit::text(ui, &path.to_string_lossy(), ui_kit::Text::Cell);
            }
            if let Some(path) = built {
                ui_kit::text(ui, &path.to_string_lossy(), ui_kit::Text::Cell);
            }
            ui.horizontal_wrapped(|ui| {
                let mut button = |label: &str, enabled, change| {
                    if ui_kit::text_button(ui, label, enabled).clicked() {
                        action = Some(change);
                    }
                };
                button(tr!("tsx.open"), !dirty && !self.path.is_empty(), Change::Open);
                button(tr!("tsx.save"), current.is_some_and(|r| r.path != Path::new(&self.path)) && !self.path.is_empty(), Change::Save);
                button(tr!("tsx.build"), !dirty && current.is_some(), Change::Build);
                button(tr!("tsx.check"), !dirty && built.is_some(), Change::Check);
                button(tr!("tsx.back"), !dirty && !self.history.past.is_empty(), Change::Back);
                button(tr!("tsx.forward"), !dirty && !self.history.future.is_empty(), Change::Forward);
            });
            if let Some(file) = current
                && dirty
                && ui_kit::text_button(ui, tr!("tsx.discard"), true).clicked()
            {
                self.draft.clone_from(&file.text);
            }
            if let Some(error) = &self.error {
                ui_kit::text(ui, error, ui_kit::Text::Error("error"));
            }
            if current.is_some() {
                self.search.draw(ui, egui::Id::unique(("tsx_buffer", self.editor)), &mut self.draft, vec![]);
            }
        });
        if let Some(change) = action {
            if matches!(change, Change::Build) {
                self.request_build(app, ui.ctx());
            } else {
                self.start(change, ui.ctx(), Vec::new());
            }
        }
    }
}

pub(crate) fn available(app: &SolveApp) -> bool {
    solidcraft_engine::solid_code::source(&app.session.doc).is_some()
        || app.tsx.as_ref().is_some_and(|panel| panel.files || panel.pending(app.session.uid))
}

// Workers finish even while a tab, collapsed section or hidden panel owns the editor.
pub(crate) fn poll(app: &mut SolveApp) {
    let Some(mut panel) = app.tsx.take() else { return };
    panel.poll(app);
    // A queued Apply belongs to the active editor only. Do not let it fire
    // unexpectedly after a tab switch, or keep a closed tab's model cache.
    let active = panel.visible && !panel.files && !app.home.open;
    panel.documents.retain(|uid, editor| {
        if !active || *uid != app.session.uid {
            editor.suspend();
        }
        crate::documents::tab_for_uid(app, *uid).is_some() || editor.dirty()
    });
    app.tsx = Some(panel);
}

pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut panel) = app.tsx.take() else { return };
    panel.body(app, ui);
    app.tsx = Some(panel);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attached_code_control_respects_the_open_editor_draft() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":36,"width":30,"height":10})).unwrap();
        assert!(h.call("document.inspect", json!({}))["result"].get("code").is_none());
        h.app.run("code.enable", json!({})).unwrap();
        let read = crate::control::execute(&mut h.app, "code.source", json!({})).unwrap();
        assert_eq!(h.call("document.selection", json!({}))["result"]["code"]["pending"], false);
        let uid = h.app.session.uid;
        let editor = crate::solid_code::Editor::draft_for_test(&h.app);
        h.app.tsx.as_mut().unwrap().documents.insert(uid, editor);
        for method in ["document.inspect", "document.selection"] {
            assert_eq!(h.call(method, json!({}))["result"]["code"]["pending"], true);
        }
        for (id, params) in [("code.source", json!({})), ("CODE.APPLY", read.clone()), ("code.enable", json!({"replace":true}))] {
            assert!(crate::control::execute(&mut h.app, id, params).unwrap_err().contains("pending draft"));
        }
        assert!(h.app.tsx.as_ref().unwrap().pending(uid));
        assert_eq!(h.app.session.execute("code.source", &json!({})).unwrap(), read);

        // MCP can stay pinned to a background document while the person switches tabs.
        let target = h.app.session.document_id.clone();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let (reply, _) = h.call_queued("document.inspect", json!({}));
        assert_eq!(reply["result"]["code"]["pending"], true, "{reply}");
        crate::documents::new_tab(&mut h.app);
        assert!(h.call("document.selection", json!({}))["result"].get("code").is_none());
        for method in ["document.inspect", "document.selection"] {
            let (reply, _) = h.call_queued(method, json!({"document":target}));
            assert_eq!(reply["result"]["code"]["pending"], true, "{reply}");
        }
        let (reply, _) = h.call_queued("engine.execute", json!({"document":target, "command":"code.apply","params":read}));
        assert!(reply["error"].as_str().is_some_and(|e| e.contains("pending draft")), "{reply}");
        assert!(h.app.tsx.as_ref().unwrap().pending(uid));

        crate::solid_code::new_design(&mut h.app).unwrap();
        let reply = h.call("document.inspect", json!({"measure":false}));
        assert_eq!(reply["result"]["code"]["kind"], "compact");
        assert_eq!(reply["result"]["code"]["pending"], false);
    }

    #[test]
    fn fresh_history_requires_explicit_part_selection_and_checks_for_races() {
        use solidcraft_engine::{Session, solid_code};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let part = h.dir.join("plate.sc");
        let mut design = Session::default();
        design.execute("solid.box", &json!({"length":10,"width":8,"height":4})).unwrap();
        design.execute("file.save", &json!({"path":part})).unwrap();
        let mut assembly = Session::default();
        assembly.execute("component.insert_design", &json!({"path":part,"structure":false,"translate":[2,3,5]})).unwrap();
        assembly.execute("code.enable", &json!({})).unwrap();
        let source = solid_code::verified(&assembly.doc).unwrap().to_owned();
        let input = h.dir.join("assembly.tsx");
        create_atomic(&input, source.as_bytes()).unwrap();
        let file = Revision::open(input.clone()).unwrap();
        let path = part.to_str().unwrap().to_owned();
        // Being beside the source is not a grant.
        assert!(build(file.clone(), None).is_err());
        assert!(build_with_assets(file.clone(), None, &[path.clone(), path.clone()]).is_err());
        assert!(build_with_assets(file.clone(), None, &["plate.sc".to_owned()]).is_err());
        assert!(build_with_assets(file.clone(), None, &[h.dir.join("other.sc").display().to_string()]).is_err());
        let mut panel = Panel { visible: true, files: true, draft: source.clone(), ..Default::default() };
        panel.history.accept(Change::Open, file.clone());
        h.app.tsx = Some(panel);
        let request = |h: &mut crate::scenario::Harness, paths: Vec<String>| {
            h.app.services.pick_files = Some(Box::new(move |_, extensions| {
                assert_eq!(extensions, &["sc", "scprt"]);
                Box::pin(std::future::ready(paths.clone()))
            }));
            let mut panel = h.app.tsx.take().unwrap();
            panel.request_build(&mut h.app, &h.ctx);
            h.app.tsx = Some(panel);
        };
        request(&mut h, Vec::new());
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert!(h.app.tsx.as_ref().unwrap().worker.is_none());
        request(&mut h, vec![path.clone()]);
        h.app.tsx.as_mut().unwrap().editor += 1;
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert!(h.app.tsx.as_ref().unwrap().worker.is_none());
        request(&mut h, vec![path.clone()]);
        crate::file_picker::tick(&mut h.app, &h.ctx);
        let (_, worker) = h.app.tsx.as_mut().unwrap().worker.take().unwrap();
        let built = worker.recv().unwrap().unwrap();
        built.verify().unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":built.design().unwrap()})).unwrap();
        assert_eq!(solid_code::verified(&reopened.doc).unwrap(), source);
        assert_eq!(reopened.doc.occurrences, assembly.doc.occurrences);
        assert!(h.app.session.doc.features.is_empty());
        let selected = file.parts.selected(std::slice::from_ref(&path)).unwrap();
        design.execute("solid.box", &json!({"length":1,"width":2,"height":3,"corner":[11,10,5]})).unwrap();
        design.execute("file.save", &json!({})).unwrap();
        assert!(file.parts.verify(&selected).is_err());
        assert!(build_with_assets(file.clone(), None, std::slice::from_ref(&path)).is_err());
        std::fs::write(input, "// edited elsewhere").unwrap();
        assert!(build_with_assets(file, None, &[path]).is_err());
    }

    #[test]
    fn build_history_uses_no_reader_and_opens_a_verified_editable_copy() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":20,"width":10,"height":4})).unwrap();
        h.app.run("code.enable", json!({})).unwrap();
        let source = solidcraft_engine::solid_code::verified(&h.app.session.doc).unwrap().to_owned();
        let input = h.dir.join("blank.tsx");
        create_atomic(&input, source.as_bytes()).unwrap();
        let file = build(Revision::open(input.clone()).unwrap(), None).unwrap();
        file.verify().unwrap();
        let design = file.design().unwrap();
        assert_eq!(design.file_name().unwrap(), "linked.sc");
        let mut session = solidcraft_engine::Session::default();
        session.execute("doc.open", &json!({"path":design})).unwrap();
        assert_eq!(solidcraft_engine::solid_code::verified(&session.doc).unwrap(), source);
        session.execute("timeline.edit", &json!({"feature":1,"set":{"length":"24 mm"}})).unwrap();
        assert_ne!(solidcraft_engine::solid_code::verified(&session.doc).unwrap(), source);
        assert_eq!(std::fs::read_to_string(input).unwrap(), source);
    }
}
