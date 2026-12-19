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
        if solidcraft_engine::solid_code::source(&app.session.doc).is_some() {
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
            self.start(change, ui.ctx());
        }
    }
}

pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut panel) = app.tsx.take() else { return };
    panel.poll(app);
    if panel.visible && !app.home.open && (panel.files || solidcraft_engine::solid_code::source(&app.session.doc).is_some()) {
        let t = solidcraft_theme::Tokens::get();
        let width = ui.available_width();
        let max = (width * 0.60).max(1.);
        let dock = ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Panel);
        dock.edge("tsx_source", ui_kit::Edge::Right)
            .default_size((width * 0.42).min(t.form_card_width * 2.2))
            .size_range(t.form_card_width.min(width * 0.35)..=max)
            .resizable(true)
            .frame(dock.edge_frame(t.panel))
            .show(ui, |ui| {
                let rect = ui.available_rect_before_wrap();
                ui.take_available_space();
                let mut content = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                content.set_clip_rect(ui.clip_rect().intersect(rect));
                ui_kit::scope(&mut content, |ui| panel.body(app, ui));
            });
    }
    app.tsx = Some(panel);
}
