//! Resolve uncertain fabrication sets before Insert PCB edits the design. Both the
//! trial board and the final insert use the command, with the same file names in the set.

use std::sync::mpsc::{self, TryRecvError};

use serde_json::{Map, Value, json};
use solidcraft_engine::{Session, io::SetRole, kernel::Stop};

use crate::{SolveApp, file_load, ui_kit};
use SetRole::{BottomCopper, BottomMask, BottomSilk, Drill, Other, Outline, TopCopper, TopMask, TopSilk};

const ROLES: [SetRole; 8] = [Outline, Drill, TopCopper, BottomCopper, TopMask, BottomMask, TopSilk, BottomSilk];
const STACK: [SetRole; 6] = [TopSilk, TopMask, TopCopper, BottomCopper, BottomMask, BottomSilk];

fn label(role: SetRole) -> &'static str {
    match role {
        Outline => tr!("pcb_roles.outline"),
        Drill => tr!("pcb_roles.drill"),
        TopCopper => tr!("pcb_roles.top_copper"),
        BottomCopper => tr!("pcb_roles.bottom_copper"),
        TopMask => tr!("pcb_roles.top_mask"),
        BottomMask => tr!("pcb_roles.bottom_mask"),
        TopSilk => tr!("pcb_roles.top_silk"),
        BottomSilk => tr!("pcb_roles.bottom_silk"),
        Other => tr!("pcb_roles.unknown"),
    }
}

struct Row {
    name: String,
    detected: SetRole,
    // 0 follows detection, 1 explicitly omits this file, then the supported roles.
    choice: usize,
}

impl Row {
    fn effective(&self) -> Option<SetRole> {
        match self.choice {
            0 => Some(self.detected),
            1 => None,
            n => ROLES.get(n - 2).copied(),
        }
    }
}

struct Files {
    rows: Vec<Row>,
    notices: Vec<String>,
}

impl Files {
    fn read(path: &str) -> Result<Self, String> {
        let reply = Session::default().execute("file.gerber_files", &json!({"path":path})).map_err(|e| e.to_string())?;
        let rows = reply["files"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|file| {
                let detected = ROLES.iter().copied().find(|r| file["role"] == r.key()).unwrap_or(Other);
                Row { name: file["name"].as_str().unwrap_or_default().into(), detected, choice: 0 }
            })
            .collect();
        Ok(Self { rows, notices: warnings(&reply).map(str::to_owned).collect() })
    }

    fn automatic(&self) -> bool {
        self.notices.is_empty() && self.rows.iter().all(|r| r.detected != Other) && self.options().is_ok()
    }

    fn options(&self) -> Result<Map<String, Value>, String> {
        let mut outline = None;
        let mut drills = Vec::new();
        let mut layers = Map::new();
        let mut names = std::collections::HashSet::new();
        for row in &self.rows {
            if !names.insert(&row.name) {
                return Err(tr!("pcb_roles.same_name", file = &row.name));
            }
            let Some(role) = row.effective() else { continue };
            let duplicate = match role {
                Other => continue,
                Drill => {
                    drills.push(&row.name);
                    if drills.len() > 16 {
                        return Err(tr!("pcb_roles.limit").into());
                    }
                    continue;
                }
                Outline => outline.replace(&row.name).is_some(),
                _ => layers.insert(role.key().into(), json!(row.name)).is_some(),
            };
            if duplicate {
                return Err(tr!("pcb_roles.duplicate", role = label(role)));
            }
        }
        let outline = outline.ok_or_else(|| tr!("pcb_roles.required").to_owned())?;
        // An absent key would silently reinstate an excluded drill or layer.
        Ok(Map::from_iter([("outline".into(), json!(outline)), ("drills".into(), json!(drills)), ("layers".into(), Value::Object(layers))]))
    }

    fn controls(&mut self, ui: &mut egui::Ui) -> bool {
        ui_kit::text(ui, tr!("pcb_roles.guide"), ui_kit::Text::Note("roles"));
        let mut changed = false;
        let mut choices = vec![tr!("pcb_roles.auto"), tr!("pcb_roles.exclude")];
        choices.extend(ROLES.map(label));
        for (i, row) in self.rows.iter_mut().enumerate() {
            let handle = format!("pcb:file:{i}");
            ui_kit::text(ui, &row.name, ui_kit::Text::Hint(&handle));
            let found = tr!("pcb_roles.detected", role = label(row.detected), number = &(i + 1).to_string());
            let before = row.choice;
            let response = ui_kit::row(ui, &found, |ui| ui_kit::dropdown_with_keyboard_close(ui, &handle, &mut row.choice, &choices));
            crate::scenario::publish_target(&handle, response.rect);
            crate::scenario::publish_target(&format!("dialog:pcb:file:{}", row.name), response.rect);
            changed |= before != row.choice;
        }
        changed
    }
}

fn warnings(reply: &Value) -> impl Iterator<Item = &str> {
    reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str)
}

enum Read {
    Files(Files),
    Board { image: Option<ui_kit::PreviewImage>, reply: Value },
}

struct Job {
    done: mpsc::Receiver<Result<Read, String>>,
    stop: Stop,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Job {
    fn start(request: &file_load::Request, preview: bool, ctx: &egui::Context) -> Result<Self, String> {
        let (send, done) = mpsc::channel();
        let path = request.path.clone();
        let (command, params) = request.command();
        let scope = request.scope.clone();
        let stop = Stop::new();
        let token = stop.clone();
        let wake = ctx.clone();
        let work = move || {
            let result = solidcraft_engine::io::vfs::scoped(scope, || {
                token.within(|| {
                    if !preview {
                        return Files::read(&path).map(Read::Files);
                    }
                    let mut scratch = Session::default();
                    let reply = scratch.execute(command, &params).map_err(|e| e.to_string())?;
                    let image = if token.is_stopped() { None } else { crate::home::thumbnail(&scratch) };
                    Ok(Read::Board { image, reply })
                })
            });
            let _ = send.send(result);
            wake.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        crate::worker::spawn_with_main_stack("pcb-preview", work).map_err(|e| e.to_string())?;
        #[cfg(target_arch = "wasm32")]
        work();
        Ok(Self { done, stop })
    }
}

/// One outstanding read at a time. Editing while a trial is running discards that
/// trial before starting the latest one. A closed question can never submit its reply.
pub(crate) struct Review {
    request: file_load::Request,
    files: Option<Files>,
    job: Option<Job>,
    dirty: bool,
    error: Option<String>,
    preview: Option<Value>,
    picture: Option<ui_kit::PreviewTextures>,
}

/// Drop this tab's preview (stopping its worker) and any reviews still in line.
/// A review for a parked design belongs to that design when the user returns.
pub(crate) fn discard_replaced(app: &mut SolveApp) {
    let tab = Some(app.docs.current_tab());
    if app.gerber_options.as_ref().is_some_and(|review| review.request.tab == tab) {
        app.gerber_options = None;
    }
    app.import_options_waiting.retain(|prompt| !matches!(prompt, crate::import_options::Prompt::Gerber(request) if request.tab == tab));
}

impl Review {
    pub(crate) fn new(request: file_load::Request) -> Self {
        Self { request, files: None, job: None, dirty: true, error: None, preview: None, picture: None }
    }

    pub(crate) fn busy(&self) -> bool {
        self.dirty || self.job.is_some()
    }

    #[cfg(test)]
    pub(crate) fn trial(&self) -> Option<&Value> {
        self.preview.as_ref()
    }

    // The import repeats the set reader's notices. Keep them visible even if a
    // role is invalid, and show each of them just once when the trial succeeds.
    fn trial_notices(&self) -> impl Iterator<Item = &str> {
        self.preview
            .iter()
            .flat_map(warnings)
            .filter(move |notice| !self.files.as_ref().is_some_and(|files| files.notices.iter().any(|seen| seen == *notice)))
    }

    fn refresh(&mut self, ctx: &egui::Context) -> Result<bool, String> {
        if let Some(job) = &self.job {
            let result = match job.done.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => Err(tr!("pcb_roles.failed").to_owned()),
            };
            self.job = None;
            if !self.dirty {
                match result? {
                    // Preserve one-step Insert for an unambiguous set. Leave the options
                    // absent so the command still owns automatic detection and job defaults.
                    Read::Files(files) if files.automatic() => return Ok(true),
                    Read::Files(files) => {
                        self.files = Some(files);
                        self.dirty = true;
                    }
                    Read::Board { image, reply } => {
                        self.preview = Some(reply);
                        self.picture = image.map(|p| ui_kit::PreviewTextures::load(ctx, "pcb-preview", p));
                    }
                }
            }
        }
        if self.dirty {
            self.dirty = false;
            if let Some(files) = &self.files {
                self.request.options = files.options()?;
            }
            self.job = Some(Job::start(&self.request, self.files.is_some(), ctx)?);
        }
        Ok(false)
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        if let Some(files) = &mut self.files {
            if files.controls(ui) {
                self.picture = None;
                self.preview = None;
                self.error = None;
                self.dirty = true;
                if let Some(job) = &self.job {
                    job.stop.stop();
                }
                ui.ctx().request_repaint();
            }
            if !files.notices.is_empty() {
                ui_kit::text(ui, tr!("pcb_roles.notices"), ui_kit::Text::Heading("detection"));
            }
            for (i, notice) in files.notices.iter().enumerate() {
                ui_kit::text(ui, notice, ui_kit::Text::Note(&format!("detection:{i}")));
            }
            if self.error.is_none() {
                for role in [Outline].into_iter().chain(STACK).chain([Drill]) {
                    for row in files.rows.iter().filter(|r| r.effective() == Some(role)) {
                        let line = tr!("pcb_roles.layer", role = label(role), file = &row.name);
                        ui_kit::text(ui, &line, ui_kit::Text::Note("stack"));
                    }
                }
            }
        }
        if let Some(error) = &self.error {
            ui_kit::text(ui, error, ui_kit::Text::Error("board"));
        } else if let Some(reply) = &self.preview {
            let summary = tr!(
                "pcb_roles.board",
                thickness = &reply["thickness"].to_string(),
                holes = &reply["holes"].to_string(),
                slots = &reply["slots"].to_string()
            );
            ui_kit::text(ui, &summary, ui_kit::Text::Hint("board"));
            if let Some(image) = &self.picture {
                let w = ui.available_width().min(solidcraft_theme::Tokens::get().form_card_width);
                let (rect, response) = ui.allocate_exact_size(egui::vec2(w, w * 200.0 / 320.0), egui::Sense::hover());
                ui_kit::file_preview(ui, response.id.with("preview"), rect, Some(image.art()), response.hovered(), 1.0);
            } else {
                ui_kit::text(ui, tr!("pcb_roles.no_image"), ui_kit::Text::Note("preview"));
            }
            for (i, notice) in self.trial_notices().enumerate() {
                ui_kit::text(ui, notice, ui_kit::Text::Note(&format!("pcb:notice:{i}")));
            }
        } else {
            ui_kit::text(ui, tr!("pcb_roles.reading"), ui_kit::Text::Hint("reading"));
        }
    }

    fn insert(self, app: &mut SolveApp, ctx: &egui::Context) {
        if let Err(e) = file_load::begin_request(app, self.request) {
            app.set_localized_status(e, true);
        }
        ctx.request_repaint();
    }

    pub(crate) fn show(mut self, app: &mut SolveApp, ctx: &egui::Context) {
        // Also cover closed tabs and replacements outside the command path, before
        // consuming a worker reply that could insert an unambiguous set immediately.
        if self.request.gerber_target_gone(app) {
            ctx.request_repaint();
            return;
        }
        let automatic = match self.refresh(ctx) {
            Ok(ready) => ready,
            Err(error) => {
                self.error = Some(error);
                false
            }
        };
        let t = solidcraft_theme::Tokens::get();
        let width = ((ctx.content_rect().width() - t.space_24 * 2.0) / t.form_card_width).clamp(0.5, 1.8);
        let (closed, action) = ui_kit::Window::new(egui::Id::unique("pcb_roles"), "import", tr!("cmd.file_insert_gerber"))
            .cards(width)
            .actions(tr!("ui.insert"), tr!("ui.cancel"), None)
            .wrap_actions()
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, self.preview.is_some(), |ui| self.body(ui));
        // Cancel wins even on the frame the automatic classification arrives.
        if closed || action == ui_kit::Action::Cancel {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            ctx.request_repaint();
        } else if automatic || (action == ui_kit::Action::Ok && self.preview.is_some()) {
            self.insert(app, ctx);
        } else {
            app.gerber_options = Some(self);
        }
    }
}
