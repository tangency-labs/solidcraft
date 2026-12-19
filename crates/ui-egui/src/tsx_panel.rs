//! Source files and native per-document Solid Code editors.
use crate::tsx_source::{Change, History, Revision, run_reader};
use crate::{SolveApp, file_load, ui_kit};
use solidcraft_engine::io::safe_write::create_atomic;
use solidcraft_engine::solid_code::Form;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    native: bool,
    files: bool,
    documents: std::collections::HashMap<u64, crate::solid_code::Editor>,
    json: Option<JsonView>,
    path: String,
    draft: String,
    editor: u64,
    history: History,
    recovery: crate::tsx_source::Recovery,
    form: Option<Form>,
    worker: Option<(Change, Receiver<Reply>)>,
    error: Option<String>,
}

type Reply = io::Result<(Revision, Option<Form>)>;

struct JsonView {
    document: Weak<solidcraft_engine::doc::Document>,
    work: Receiver<Result<String, String>>,
    result: Option<Result<String, String>>,
}

impl JsonView {
    fn read(app: &SolveApp, ctx: &egui::Context) -> Self {
        let doc = app.session.doc.clone();
        let document = Arc::downgrade(&doc);
        let ctx = ctx.clone();
        let (send, work) = channel();
        let task = std::thread::Builder::new().name("solid-code-json".into()).spawn(move || {
            let data = solidcraft_engine::io::write_design(&doc).map_err(|e| e.to_string()).and_then(|bytes| {
                if bytes.len() > 512 * 1024 {
                    return Err("JSON preview exceeds 512 KiB".to_owned());
                }
                String::from_utf8(bytes).map_err(|e| e.to_string())
            });
            let _ = send.send(data);
            ctx.request_repaint();
        });
        Self { document, work, result: task.err().map(|e| Err(e.to_string())) }
    }

    fn show(&mut self, app: &SolveApp, ui: &mut egui::Ui) {
        if self.result.is_none() {
            self.result = match self.work.try_recv() {
                Ok(data) => Some(data),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(tr!("tsx.stopped").to_owned())),
            };
        }
        if !self.document.ptr_eq(&Arc::downgrade(&app.session.doc)) {
            ui_kit::text(ui, tr!("tsx.stale_json"), ui_kit::Text::Cell);
        } else {
            match &self.result {
                Some(Ok(text)) => {
                    ui_kit::read_only_text(ui, text);
                }
                Some(Err(error)) => {
                    ui_kit::text(ui, error, ui_kit::Text::Error("error"));
                }
                None => {
                    ui_kit::text(ui, tr!("tsx.busy"), ui_kit::Text::Cell);
                }
            }
        }
        if ui_kit::text_button(ui, tr!("tsx.refresh"), self.result.is_some()).clicked() {
            *self = Self::read(app, ui.ctx());
        }
    }
}

pub fn configured() -> Option<Panel> {
    (std::env::var_os("SOLIDCRAFT_TSX_PANEL").as_deref() == Some(std::ffi::OsStr::new("1")))
        .then(|| Panel { visible: std::env::var_os("SOLIDCRAFT_TSX_SHOW").is_some(), ..Default::default() })
}

impl Panel {
    fn start(&mut self, change: Change, ctx: &egui::Context) {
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
                Change::Build => {
                    let reader = std::env::var_os("SOLIDCRAFT_TSX_RUNTIME")
                        .map(PathBuf::from)
                        .ok_or_else(|| io::Error::other("Set SOLIDCRAFT_TSX_RUNTIME to the trusted static reader"))?;
                    file.build(create_atomic, |input, output| run_reader(&reader, input, output))
                }
                _ => {
                    file.verify()?;
                    Ok(file)
                }
            }
        };
        match std::thread::Builder::new().name("tsx-source".into()).stack_size(16 << 20).spawn(move || {
            let _ = send.send(job().map(|revision| {
                let form = Form::parse(&revision.text);
                (revision, form)
            }));
            ctx.request_repaint();
        }) {
            Ok(_) => self.worker = Some((change, receive)),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn poll(&mut self, app: &mut SolveApp) {
        let Some((change, receive)) = self.worker.take() else { return };
        let (revision, form) = match receive.try_recv() {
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
        self.form = form;
        self.editor = self.editor.wrapping_add(1);
        self.history.accept(change, revision);
    }

    fn body(&mut self, app: &mut SolveApp, ui: &mut egui::Ui) {
        let (native, code) = ui_kit::button_pair(
            ui,
            "solid_code_mode",
            [self.native, !self.native],
            [
                ui_kit::PairButton { key: "native_json", label: tr!("tsx.native"), icon: None },
                ui_kit::PairButton { key: "solid_code", label: tr!("tsx.mode"), icon: None },
            ],
        );
        if native || code {
            self.native = native;
        }
        if self.native {
            ui_kit::text(ui, tr!("tsx.native_hint"), ui_kit::Text::Cell);
            if self.history.current.as_ref().is_some_and(|file| file.text != self.draft) {
                ui_kit::text(ui, tr!("tsx.draft"), ui_kit::Text::Cell);
            }
            self.json.get_or_insert_with(|| JsonView::read(app, ui.ctx())).show(app, ui);
            return;
        }
        if solidcraft_engine::solid_code::source(&app.session.doc).is_some() {
            if ui_kit::text_button(ui, if self.files { tr!("tsx.current") } else { tr!("tsx.files") }, true).clicked() {
                self.files = !self.files
            }
            if !self.files {
                self.documents.entry(app.session.uid).or_default().body(app, ui);
                return;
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
                if let Some(form) = self.form.as_mut().filter(|form| form.source == self.draft) {
                    let mut edit = None;
                    for field in &form.fields {
                        let mut value = field.value;
                        let response = ui_kit::row(ui, &field.name, |ui| ui_kit::scalar_field(ui, &mut value, 0.0..=1e9));
                        if response.changed() && value != field.value {
                            edit = Some((field.id.clone(), value));
                        }
                    }
                    if let Some((id, value)) = edit {
                        self.error = (!form.set(&mut self.draft, &id, value)).then(|| tr!("tsx.number").to_owned());
                    }
                } else {
                    ui_kit::text(ui, tr!("tsx.text_only"), ui_kit::Text::Cell);
                }
                ui_kit::source_field(ui, egui::Id::unique(("tsx_buffer", self.editor)), &mut self.draft);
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
        });
        if let Some(error) = &self.error {
            ui_kit::text(ui, error, ui_kit::Text::Error("error"));
        }
        if let Some(change) = action {
            self.start(change, ui.ctx());
        }
    }
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut panel) = app.tsx.take() else { return };
    panel.poll(app);
    if panel.visible {
        let (closed, action) = ui_kit::Window::new(egui::Id::unique("tsx_source"), "inspect", tr!("tsx.title"))
            .cards(2.0)
            .fields()
            .actions("", tr!("ui.close"), None)
            .show(ctx, true, |ui| panel.body(app, ui));
        if closed || action != ui_kit::Action::None {
            panel.visible = false;
        }
    }
    app.tsx = Some(panel);
}
